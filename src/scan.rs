//! Value scans and explicit opt-in memory access for same-user Linux games.
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    ops::Range,
    os::unix::fs::MetadataExt,
    sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
};

const BLOCK: usize = 256 * 1024;
const MAX_HITS: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessMode {
    ReadOnly,
    ReadWrite,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    pub(crate) started: u64,
    image: (u64, u64),
}

impl Process {
    fn identify(pid: u32, uid: u32) -> Result<Self> {
        let root = format!("/proc/{pid}");
        ensure!(
            pid != std::process::id() && fs::metadata(&root)?.uid() == uid,
            "Select a game owned by the current user"
        );
        let exe = fs::metadata(format!("{root}/exe"))?;
        let stat = fs::read_to_string(format!("{root}/stat"))?;
        let (prefix, fields) = stat
            .rsplit_once(')')
            .context("Invalid process information")?;
        let name = prefix
            .split_once('(')
            .context("No process name")?
            .1
            .to_owned();
        let started = fields
            .split_whitespace()
            .nth(19)
            .context("No process start time")?
            .parse()?;
        Ok(Self {
            pid,
            name,
            started,
            image: (exe.dev(), exe.ino()),
        })
    }

    pub fn by_pid(pid: u32) -> Result<Self> {
        Self::identify(pid, fs::metadata("/proc/self")?.uid()).map_err(access::classify)
    }
    pub fn list() -> Result<Vec<Self>> {
        let uid = fs::metadata("/proc/self")?.uid();
        let mut items = Vec::new();
        for entry in fs::read_dir("/proc")?.flatten() {
            if let Ok(pid) = entry.file_name().to_string_lossy().parse()
                && let Ok(process) = Self::identify(pid, uid)
            {
                items.push(process);
            }
        }
        items.sort_by_cached_key(|p| (p.name.to_lowercase(), p.pid));
        Ok(items)
    }

    pub fn check(&self) -> Result<()> {
        let uid = fs::metadata("/proc/self")?.uid();
        let current = Self::identify(self.pid, uid).map_err(access::classify)?;
        ensure!(
            current.started == self.started && current.image == self.image,
            AccessError::Replaced
        );
        Ok(())
    }

    fn maps(&self) -> Result<String> {
        let bytes =
            fs::read(format!("/proc/{}/maps", self.pid)).map_err(|e| access::classify(e.into()))?;
        ensure!(!bytes.is_empty(), AccessError::Closed);
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
    fn ranges(&self) -> Result<Vec<Range<u64>>> {
        let ranges = regions(&self.maps()?);
        ensure!(!ranges.is_empty(), "No writable regions");
        Ok(ranges)
    }

    pub fn coverage_mib(&self) -> Result<u64> {
        self.check()?;
        Ok(self
            .ranges()?
            .iter()
            .map(|r| r.end - r.start)
            .sum::<u64>()
            .div_ceil(1024 * 1024))
    }

    pub fn attach(&self) -> Result<Session> {
        self.attach_mode(AccessMode::ReadOnly)
    }

    pub fn attach_writable(&self) -> Result<Session> {
        self.attach_mode(AccessMode::ReadWrite)
    }

    pub fn attach_writable_with_policy(&self, policy: WritePolicy) -> Result<Session> {
        Ok(self.attach_writable()?.with_write_policy(policy))
    }

    pub fn attach_mode(&self, mode: AccessMode) -> Result<Session> {
        self.check()?;
        let mut options = OpenOptions::new();
        options.read(true);
        if mode == AccessMode::ReadWrite {
            options.write(true);
        }
        let memory = options
            .open(format!("/proc/{}/mem", self.pid))
            .map_err(|e| access::classify(e.into()))?;
        self.check()?;
        Ok(Session {
            process: self.clone(),
            memory,
            mode,
            write_policy: WritePolicy::default(),
            watch_maps: Default::default(),
            read_maps: Default::default(),
            remote_allocations: Default::default(),
            named_allocations: Default::default(),
            threads: Default::default(),
            borrowing: Default::default(),
            mono: Default::default(),
            speed: Default::default(),
        })
    }
}

mod access;
pub mod asm;
mod chains;
mod commonality;
mod debugger;
pub mod disasm;
mod elf;
mod freeze;
mod launch;
mod modules;
pub mod mono;
mod pointers;
mod remote;
mod watchpoint;
pub use access::AccessError;
pub use asm::{AsmItem, assemble_block, assemble_line};
pub use chains::Chain;
pub use commonality::{
    CommonalityOptions, CommonalityReport, CompareKind, OffsetCommonality, RegisterCommonality,
    SeparationKind, analyze_registers, classify_separation,
};
pub use debugger::{
    CodeView, DebugCommand, DebugRegister, DebugSnapshot, GameDebugger, GpReg, MAX_BREAKPOINTS,
    StackSlot, StopReason,
};
pub use disasm::{
    Instruction, disassemble_bytes, format_ce_disassembly, instruction_size_bytes, nop_bytes,
    split_disassembled,
};
pub use freeze::{FreezeStatus, Freezer};
pub use launch::{Launched, enable_subreaper, is_subreaper, reap_adopted};
pub use modules::{Module, ModuleFormat};
pub use pointers::{PointerPath, PointerScanOptions, PointerScanResult};
pub(crate) use remote::CaveOwner;
pub use remote::{
    GuardedPatch, MAX_REMOTE_ALLOCATIONS, MAX_REMOTE_SIZE, MAX_TOTAL_REMOTE_BYTES,
    RemoteAllocation, RemoteProt,
};
pub use watchpoint::{
    AccessWatcher, AccessedAddressEntry, InstructionAddressWatcher, InstructionWatchReport,
    WatchAccess, WatchHitEntry, WatchRegisters, WatchReport, WatchSpec, previous_opcode_in_bytes,
};
mod pagemap;
mod query;
pub use offline::{GROUP, Request};
pub(crate) use query::LiveBudget;
pub use query::{Match, Matches};
mod source;
use source::Source;
mod write;
pub use write::{MAX_WRITE, WritePolicy};
mod baseline;
pub mod memory;
pub(crate) mod offline;
mod resolve;
mod speed;
mod threads;
pub use resolve::{MemoryImage, Reading, Watch};
pub(crate) use resolve::{Offline, OfflineTarget, StaticExpr};
pub use speed::MAX_SPEED;
mod value;
use baseline::Page;
pub(crate) use value::DisplayMode;
use value::{Exact, Sample};
pub use value::{Filter, Kind};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub address: u64,
    previous: Sample,
    value: Sample,
}

#[derive(Clone, Copy, Debug)]
pub struct ScanOptions {
    pub limit_mib: usize,
    /// Try every starting byte for numbers. Refinements inherit the first scan's stride.
    pub unaligned: bool,
}

impl From<usize> for ScanOptions {
    fn from(limit_mib: usize) -> Self {
        Self {
            limit_mib,
            unaligned: false,
        }
    }
}

#[derive(Debug)]
pub struct Snapshot {
    hits: Vec<Hit>,
    pages: Vec<Page>,
    page_storage: usize,
    count: usize,
    kind: Kind,
    width: usize,
    stride: usize,
    pub skipped_bytes: u64,
    pub lost: usize,
    process: Option<Process>,
}
impl Snapshot {
    fn new(process: Option<Process>, kind: Kind, width: usize) -> Self {
        Self {
            process,
            kind,
            width,
            stride: if kind.text() { 1 } else { width },
            hits: vec![],
            pages: vec![],
            page_storage: 0,
            count: 0,
            skipped_bytes: 0,
            lost: 0,
        }
    }
    pub fn record(&self, index: usize, description: String) -> Option<crate::Record> {
        let hit = self.hits.get(index)?;
        Some(crate::Record::direct(
            description,
            crate::Address {
                location: hit.address,
                kind: self.kind,
                bytes: self.width,
            },
        ))
    }

    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }
    pub fn count(&self) -> usize {
        self.count
    }
    pub fn kind(&self) -> Kind {
        self.kind
    }
    pub fn unaligned(&self) -> bool {
        !self.kind.text() && self.stride < self.width
    }
    /// Conservative history budget. Shared pages count once per retained snapshot.
    pub fn estimated_bytes(&self) -> usize {
        let extra = if self.width > 8 {
            2 * (self.width + 32)
        } else {
            0
        };
        self.hits.capacity() * std::mem::size_of::<Hit>()
            + self.hits.len() * extra
            + self.pages.capacity() * std::mem::size_of::<Page>()
            + self.page_storage
    }
    pub fn display(&self, index: usize) -> (String, String) {
        let h = &self.hits[index];
        (
            self.kind.format(h.previous.bytes(self.width)),
            self.kind.format(h.value.bytes(self.width)),
        )
    }
    fn check_next(&self, filter: &Filter) -> Result<()> {
        match filter {
            Filter::Between(b) => ensure!(b.kind == self.kind, "Next scan requires the same type"),
            Filter::Exact(e) => ensure!(
                e.kind == self.kind && e.data.len() == self.width,
                "Next scan requires the same type and encoded length ({} bytes)",
                self.width
            ),
            Filter::Rounded(r) => ensure!(r.kind == self.kind, "Next scan requires the same type"),
            Filter::Unknown(_) => anyhow::bail!("Unknown is only available for the first scan"),
            Filter::Increased | Filter::Decreased if self.kind.text() => {
                anyhow::bail!("Text supports Exact, Changed and Unchanged")
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    cancelled: std::sync::Arc<AtomicBool>,
    external_cancel: Option<std::sync::Arc<AtomicBool>>,
    deadline: std::sync::Mutex<Option<std::time::Instant>>,
    has_deadline: AtomicBool,
    /// Nanoseconds added to the deadline by [`Self::search`].
    searched: AtomicU64,
    search_allowance: std::time::Duration,
}

impl Progress {
    pub(crate) fn with_deadline(deadline: std::time::Instant) -> Self {
        Self {
            deadline: std::sync::Mutex::new(Some(deadline)),
            has_deadline: AtomicBool::new(true),
            ..Self::default()
        }
    }
    pub(crate) fn with_deadline_and_cancel(
        deadline: std::time::Instant,
        external_cancel: std::sync::Arc<AtomicBool>,
    ) -> Self {
        Self {
            external_cancel: Some(external_cancel),
            deadline: std::sync::Mutex::new(Some(deadline)),
            has_deadline: AtomicBool::new(true),
            ..Self::default()
        }
    }
    pub(crate) fn deadline(&self) -> Option<std::time::Instant> {
        *self.deadline.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(crate) fn reset_deadline(&self, deadline: Option<std::time::Instant>) {
        use std::sync::atomic::Ordering::SeqCst;
        *self.deadline.lock().unwrap_or_else(|e| e.into_inner()) = deadline;
        self.has_deadline.store(deadline.is_some(), SeqCst);
        self.cancelled.store(false, SeqCst);
        self.searched.store(0, Relaxed);
    }
    /// Let memory searches run up to this long, per command, on top of the
    /// deadline. They take seconds in a big game, whatever the script does.
    pub(crate) fn allow_searches(mut self, extra: std::time::Duration) -> Self {
        self.search_allowance = extra;
        self
    }
    pub(crate) fn search<T>(&self, search: impl FnOnce() -> T) -> T {
        let left = self.search_allowance.saturating_sub(self.searched());
        let Some(saved) = self.deadline().filter(|_| !left.is_zero()) else {
            return search();
        };
        let move_to = |extra| {
            let next = saved.checked_add(extra).unwrap_or(saved);
            *self.deadline.lock().unwrap_or_else(|e| e.into_inner()) = Some(next);
        };
        let start = std::time::Instant::now();
        move_to(left);
        let result = search();
        let spent = start.elapsed().min(left);
        move_to(spent);
        self.searched.fetch_add(spent.as_nanos() as u64, Relaxed);
        result
    }
    pub(crate) fn searched(&self) -> std::time::Duration {
        std::time::Duration::from_nanos(self.searched.load(Relaxed))
    }
    pub(crate) fn pause_deadline(&self) -> (std::time::Instant, Option<std::time::Instant>) {
        use std::sync::atomic::Ordering::SeqCst;
        let paused_at = std::time::Instant::now();
        let saved = self
            .deadline
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        self.has_deadline.store(false, SeqCst);
        (paused_at, saved)
    }
    pub(crate) fn resume_deadline(
        &self,
        paused_at: std::time::Instant,
        saved: Option<std::time::Instant>,
    ) {
        use std::sync::atomic::Ordering::SeqCst;
        let extended = saved
            .and_then(|d| d.checked_add(paused_at.elapsed()))
            .or(saved);
        *self.deadline.lock().unwrap_or_else(|e| e.into_inner()) = extended;
        self.has_deadline.store(extended.is_some(), SeqCst);
    }
    pub fn fraction(&self) -> f32 {
        self.done.load(Relaxed) as f32 / self.total.load(Relaxed).max(1) as f32
    }
    pub fn cancel(&self) {
        use std::sync::atomic::Ordering::SeqCst;
        self.cancelled.store(true, SeqCst);
    }
    /// Lets a run that has a progress of its own stop together with this one.
    pub fn cancel_flag(&self) -> std::sync::Arc<AtomicBool> {
        self.cancelled.clone()
    }
    pub(crate) fn external_cancelled(&self) -> bool {
        self.external_cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst))
    }
    pub fn cancelled(&self) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        if self.external_cancelled() {
            return true;
        }
        if self.cancelled.load(SeqCst) {
            return true;
        }
        if self.has_deadline.load(SeqCst)
            && let Some(deadline) = *self.deadline.lock().unwrap_or_else(|e| e.into_inner())
            && std::time::Instant::now() >= deadline
        {
            self.cancelled.store(true, SeqCst);
            return true;
        }
        false
    }
    pub(crate) fn check(&self) -> Result<()> {
        ensure!(!self.cancelled(), AccessError::Cancelled);
        Ok(())
    }
}

fn regions(maps: &str) -> Vec<Range<u64>> {
    mappings(maps, false)
}
fn mappings(maps: &str, inspect: bool) -> Vec<Range<u64>> {
    readable(maps)
        .filter(|r| inspect || r.flags & 2 != 0)
        .map(|r| r.span)
        .collect()
}
pub(super) fn writable_ranges(maps: &str, policy: WritePolicy) -> Vec<Range<u64>> {
    readable(maps)
        .filter(|r| match policy {
            WritePolicy::PrivateData => r.permissions == "rw-p",
            WritePolicy::PrivateWritable => matches!(r.permissions.as_str(), "rw-p" | "rwxp"),
            WritePolicy::CodePatch => matches!(r.permissions.as_str(), "rw-p" | "r-xp" | "rwxp"),
            WritePolicy::AllWritable => r.flags & 2 != 0,
        })
        .map(|r| r.span)
        .collect()
}

/// Return true when `[address, end)` lies within a single private writable
/// mapping (`rw-p` or `rwxp`), used to verify session-owned script caves.
pub(super) fn is_private_writable_cave(maps: &str, address: u64, end: u64) -> bool {
    readable(maps)
        .filter(|r| matches!(r.permissions.as_str(), "rw-p" | "rwxp"))
        .any(|r| r.span.start <= address && end <= r.span.end)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionInfo {
    pub base: u64,
    pub size: u64,
    pub flags: u8,
    pub kind: u32,
}

pub(crate) fn protect_from_flags(flags: u8) -> u32 {
    let mut protect = if flags & 4 != 0 {
        0x08
    } else if flags & 2 != 0 {
        0x04
    } else {
        0x02
    };
    if flags & 1 != 0 {
        protect <<= 4;
    }
    protect
}

#[derive(Clone, Debug)]
pub struct Region {
    pub span: Range<u64>,
    pub permissions: String,
    pub name: String,
    flags: u8,
    kind: u32,
}

impl Region {
    pub fn info(&self) -> RegionInfo {
        RegionInfo {
            base: self.span.start,
            size: self.span.end - self.span.start,
            flags: self.flags,
            kind: self.kind,
        }
    }
}

fn readable(maps: &str) -> impl Iterator<Item = Region> + '_ {
    maps.lines().filter_map(|line| {
        let mut parts = line.split_whitespace();
        let (start, end) = parts.next()?.split_once('-')?;
        let flags = parts.next()?;
        let [
            b'r',
            write @ (b'w' | b'-'),
            execute @ (b'x' | b'-'),
            sharing @ (b's' | b'p'),
        ] = *flags.as_bytes()
        else {
            return None;
        };
        let inode = parts.nth(2)?;
        let name = parts.collect::<Vec<_>>().join(" ");
        if name.starts_with("/dev/") || name.starts_with("[vvar") {
            return None;
        }
        let start = u64::from_str_radix(start, 16).ok()?;
        let end = u64::from_str_radix(end, 16).ok()?;
        if start >= end || start % 4 != 0 || end % 4 != 0 {
            return None;
        }
        let file = inode != "0" || name.starts_with('/');
        let kind = if file && execute == b'x' {
            0x1000000
        } else if file || sharing == b's' {
            0x40000
        } else {
            0x20000
        };
        Some(Region {
            span: start..end,
            permissions: flags.into(),
            name,
            kind,
            flags: u8::from(execute == b'x')
                | u8::from(write == b'w') << 1
                | u8::from(file && sharing == b'p' && write == b'w') << 2,
        })
    })
}

impl Session {
    pub fn readable_regions(&self) -> Result<Vec<Region>> {
        self.process.check()?;
        let rows = readable(&self.process.maps()?).collect();
        self.process.check()?;
        Ok(rows)
    }
}

pub struct Session {
    process: Process,
    // Pin the original address space across filters, including after PID reuse.
    memory: File,
    mode: AccessMode,
    write_policy: WritePolicy,
    watch_maps: std::sync::Mutex<Option<std::sync::Arc<resolve::WatchMaps>>>,
    read_maps: std::sync::Mutex<Option<(std::time::Instant, Vec<Range<u64>>)>>,
    remote_allocations: std::sync::Mutex<remote::RemoteAllocBudget>,
    named_allocations: std::sync::Mutex<remote::NamedAllocations>,
    threads: std::sync::Mutex<Vec<threads::StartedThread>>,
    /// Held while a game thread is borrowed.
    borrowing: std::sync::Mutex<()>,
    /// The helper thread inside a game that uses Mono or IL2CPP.
    mono: std::sync::Mutex<Option<mono::Bridge>>,
    /// Block with the replaced clocks, and the current speed.
    speed: std::sync::Mutex<Option<(u64, f64)>>,
}
impl Session {
    pub fn process(&self) -> &Process {
        &self.process
    }

    pub fn mode(&self) -> AccessMode {
        self.mode
    }

    pub fn is_writable(&self) -> bool {
        self.mode == AccessMode::ReadWrite
    }

    pub fn write_policy(&self) -> WritePolicy {
        self.write_policy
    }

    pub fn with_write_policy(mut self, policy: WritePolicy) -> Self {
        self.write_policy = policy;
        self
    }

    /// Only direct, user-selected values inside eligible game data mappings.
    /// A stale individual address must not hide other live values.
    pub fn sample(&self, addresses: &[crate::Address]) -> Result<Vec<Option<String>>> {
        let watches: Vec<_> = addresses.iter().copied().map(Watch::from).collect();
        let results = self.observe(&watches.iter().collect::<Vec<_>>(), &Default::default())?;
        Ok(results
            .into_iter()
            .map(|r| r.ok().map(|v| v.value))
            .collect())
    }

    pub fn run(
        &self,
        before: Option<&Snapshot>,
        filter: Filter,
        progress: &Progress,
    ) -> Result<Snapshot> {
        self.scan(before, filter, progress, 512)
    }

    pub fn scan(
        &self,
        before: Option<&Snapshot>,
        filter: Filter,
        progress: &Progress,
        options: impl Into<ScanOptions>,
    ) -> Result<Snapshot> {
        self.process.check()?;
        if let Some(old) = before {
            ensure!(
                old.process.as_ref() == Some(&self.process),
                "Results belong to a different process"
            );
        }
        let options = options.into();
        let maps = self.process.maps()?;
        let mut ranges = regions(&maps);
        ensure!(!ranges.is_empty(), "No writable regions");
        let mut skipped = 0;
        if before.is_none() && matches!(filter, Filter::Unknown(_)) {
            ensure!(
                (1..=4096).contains(&options.limit_mib),
                "Snapshot limit must be 1–4096 MiB"
            );
            if ranges.iter().map(|r| r.end - r.start).sum::<u64>()
                > options.limit_mib as u64 * 1024 * 1024
            {
                (ranges, skipped) = pagemap::populated(self.process.pid, &maps, progress)?;
            }
        }
        let mut out = search(
            &self.memory,
            self.process.clone(),
            &ranges,
            before,
            filter,
            progress,
            options,
        )?;
        out.skipped_bytes += skipped;
        self.process.check()?;
        progress.check()?;
        Ok(out)
    }
}

fn search(
    file: &impl Source,
    process: impl Into<Option<Process>>,
    ranges: &[Range<u64>],
    before: Option<&Snapshot>,
    filter: Filter,
    progress: &Progress,
    options: impl Into<ScanOptions>,
) -> Result<Snapshot> {
    progress.check()?;
    let process = process.into();
    let options = options.into();
    if matches!(filter, Filter::Between(_)) {
        ensure!(
            (1..=4096).contains(&options.limit_mib),
            "Snapshot limit must be 1–4096 MiB"
        );
    }
    if let Some(old) = before {
        old.check_next(&filter)?;
        let mut out = Snapshot::new(process, old.kind, old.width);
        out.stride = old.stride;
        if old.pages.is_empty() {
            refine(file, ranges, &old.hits, &filter, progress, &mut out)?;
            out.count = out.hits.len();
        } else {
            baseline::refine(
                file,
                ranges,
                old,
                &filter,
                progress,
                &mut out,
                options.limit_mib,
            )?;
        }
        return Ok(out);
    }
    let kind = match &filter {
        Filter::Exact(e) if e.kind.text() => {
            let mut out = Snapshot::new(process, e.kind, e.data.len());
            first_text(file, ranges, e, progress, &mut out)?;
            out.count = out.hits.len();
            return Ok(out);
        }
        Filter::Exact(e) => e.kind,
        Filter::Rounded(r) => r.kind,
        Filter::Between(b) => b.kind,
        Filter::Unknown(kind) => {
            ensure!(!kind.text(), "Unknown requires a numeric type");
            *kind
        }
        _ => anyhow::bail!("Start with Exact, Between or Unknown"),
    };
    let mut out = Snapshot::new(process, kind, kind.width());
    if options.unaligned {
        out.stride = 1;
    }
    baseline::first(file, ranges, &filter, progress, options.limit_mib, &mut out)?;
    Ok(out)
}

// Short reads are consumed before advancing. Never join text across read errors
// or mapping boundaries. Each block starts at a page-aligned address on Linux.
fn blocks_shard(
    file: &impl Source,
    ranges: &[Range<u64>],
    progress: &Progress,
    mut visit: impl FnMut(u64, &[u8], bool) -> Result<()>,
) -> Result<u64> {
    let mut buffer = vec![0; BLOCK];
    let mut skipped = 0;
    for range in ranges {
        let mut at = range.start;
        let mut contiguous = false;
        while at < range.end {
            progress.check()?;
            let len = (range.end - at).min(BLOCK as u64) as usize;
            let step = match file.chunk(&mut buffer[..len], at) {
                Ok(0) => anyhow::bail!(AccessError::Closed),
                Ok(n) => {
                    visit(at, &buffer[..n], contiguous)?;
                    contiguous = true;
                    n
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if matches!(e.raw_os_error(), Some(5 | 14)) => {
                    let skip = len.min(4096 - (at as usize & 4095));
                    skipped += skip as u64;
                    contiguous = false;
                    skip
                }
                Err(e) => return Err(access::classify_at(e.into(), at)),
            };
            at += step as u64;
            progress.done.fetch_add(step as u64, Relaxed);
        }
    }
    Ok(skipped)
}

fn blocks(
    file: &impl Source,
    ranges: &[Range<u64>],
    progress: &Progress,
    visit: impl FnMut(u64, &[u8], bool) -> Result<()>,
) -> Result<u64> {
    let total = ranges.iter().map(|r| r.end - r.start).sum::<u64>();
    progress.total.store(total, Relaxed);
    let skipped = blocks_shard(file, ranges, progress, visit)?;
    ensure!(skipped < total, "No region could be read");
    Ok(skipped)
}

fn first_text(
    file: &impl Source,
    ranges: &[Range<u64>],
    needle: &Exact,
    progress: &Progress,
    out: &mut Snapshot,
) -> Result<()> {
    let value = Sample::new(&needle.data);
    let mut found = |address: u64| -> Result<()> {
        ensure!(
            out.hits.len() < MAX_HITS,
            "More than one million matches. Choose a less common value."
        );
        out.hits.push(Hit {
            address,
            previous: value.clone(),
            value: value.clone(),
        });
        Ok(())
    };
    let finder = memchr::memmem::Finder::new(&needle.data);
    let mut joined = Vec::new();
    let width = needle.data.len();
    out.skipped_bytes = blocks(file, ranges, progress, |at, data, contiguous| {
        if !contiguous {
            joined.clear();
        }
        let start = at - joined.len() as u64;
        joined.extend_from_slice(data);
        let mut pos = 0;
        while let Some(i) = finder.find(&joined[pos..]) {
            pos += i;
            found(start + pos as u64)?;
            pos += 1; // Overlapping substring matches are valid.
        }
        let keep = (width - 1).min(joined.len());
        let offset = joined.len() - keep;
        joined.copy_within(offset.., 0);
        joined.truncate(keep);
        Ok(())
    })?;
    Ok(())
}

fn refine(
    file: &impl Source,
    ranges: &[Range<u64>],
    old: &[Hit],
    filter: &Filter,
    progress: &Progress,
    out: &mut Snapshot,
) -> Result<()> {
    progress.total.store(old.len() as u64, Relaxed);
    let mut region = 0;
    let mut i = 0;
    let mut bytes = [0; 8192];
    let width = out.width;
    while i < old.len() {
        progress.check()?;
        let start = old[i].address;
        while region < ranges.len() && ranges[region].end <= start {
            region += 1;
        }
        if region == ranges.len()
            || !ranges[region].contains(&start)
            || width as u64 > ranges[region].end - start
        {
            out.lost += 1;
            i += 1;
        } else {
            // Coalesce nearby candidates within the same page and mapping.
            let end = ranges[region].end.min((start | 4095).saturating_add(1));
            let mut j = i + 1;
            while j < old.len() && old[j].address <= end.saturating_sub(width as u64) {
                j += 1;
            }
            let n = (old[j - 1].address + width as u64 - start) as usize;
            match file.fill(&mut bytes[..n], start) {
                Ok(()) => {
                    for hit in &old[i..j] {
                        let pos = (hit.address - start) as usize;
                        let value = &bytes[pos..pos + width];
                        if filter.accepts(out.kind, hit.value.bytes(width), value) {
                            ensure!(
                                (out.hits.len() + 1) * width <= 64 * 1024 * 1024,
                                "Too many long text matches to keep. Choose a more specific string."
                            );
                            out.hits.push(Hit {
                                address: hit.address,
                                previous: hit.value.clone(),
                                value: Sample::new(value),
                            });
                        }
                    }
                }
                Err(e) if matches!(e.raw_os_error(), Some(5 | 14)) => out.lost += j - i,
                Err(e) => return Err(access::classify_at(e.into(), start)),
            }
            i = j;
        }
        progress.done.store(i as u64, Relaxed);
    }
    ensure!(
        old.is_empty() || out.lost < old.len(),
        "All candidate addresses are unavailable"
    );
    Ok(())
}

#[cfg(test)]
mod tests;
