//! Multi-thread Stop-All, Linux 6.4+ SUD save/restore, `CS == 0x33` syscall
//! thread selection, Wine/Proton detection, remote syscalls
//! (`mmap`/`munmap`/`mprotect`), and RIP-guarded code patching.

use crate::error::PtraceError;

/// Maximum allocation/protection/unmap size allowed by remote memory helpers (16 MiB).
pub const MAX_REMOTE_SIZE: usize = 16 * 1024 * 1024;

/// Maximum nearby search radius (±2 GiB minus one 64 KiB guard margin) for
/// `rel32`-reachable allocations.
pub const NEAR_SEARCH_RADIUS: u64 = 0x7FFF_0000;

/// Memory protection flags for [`remote_mmap`] and [`remote_mprotect`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemProt {
    pub read: bool,
    pub write: bool,
    pub exec: bool,
}

impl MemProt {
    pub const NONE: Self = Self {
        read: false,
        write: false,
        exec: false,
    };
    pub const R: Self = Self {
        read: true,
        write: false,
        exec: false,
    };
    pub const RW: Self = Self {
        read: true,
        write: true,
        exec: false,
    };
    pub const RX: Self = Self {
        read: true,
        write: false,
        exec: true,
    };
    pub const RWX: Self = Self {
        read: true,
        write: true,
        exec: true,
    };

    pub const fn new(read: bool, write: bool, exec: bool) -> Self {
        Self { read, write, exec }
    }
}

/// A single contiguous code patch applied atomically under Stop-All + RIP guard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodePatch {
    /// Target virtual address to patch.
    pub address: u64,
    /// Optional expected pre-image bytes; if present and mismatched,
    /// [`guarded_code_patch`] returns [`PtraceError::StaleBytes`] without writing.
    pub expected: Option<Vec<u8>>,
    /// Replacement bytes to write.
    pub bytes: Vec<u8>,
}

/// Returns `true` if the executable path or basename identifies a Wine/Proton
/// loader (`wine`, `wine64`, `wine-preloader`, `wine64-preloader`), matching
/// Cheat Engine's `native_backend.c:89-103`.
pub fn is_wine_exe_name(name: &str) -> bool {
    let stripped = name.strip_suffix(" (deleted)").unwrap_or(name);
    let base = stripped.rsplit('/').next().unwrap_or(stripped);
    matches!(
        base,
        "wine" | "wine64" | "wine-preloader" | "wine64-preloader"
    )
}

/// Inspects `/proc/<pid>/exe` and `/proc/<pid>/comm` to detect Wine/Proton
/// processes (used for diagnostics and Wine/WoW64 address-space gap selection).
#[cfg(target_os = "linux")]
pub fn is_wine_process(pid: u32) -> Result<bool, PtraceError> {
    if pid == 0 {
        return Err(PtraceError::InvalidArgument(
            "target pid must be non-zero".into(),
        ));
    }

    let exe_path = format!("/proc/{pid}/exe");
    match std::fs::read_link(&exe_path) {
        Ok(target) => {
            if is_wine_exe_name(&target.to_string_lossy()) {
                return Ok(true);
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if !std::path::Path::new(&format!("/proc/{pid}")).exists() {
                return Err(PtraceError::ProcessExited);
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            return Err(PtraceError::PermissionDenied);
        }
        Err(_) => {}
    }

    let comm_path = format!("/proc/{pid}/comm");
    match std::fs::read_to_string(&comm_path) {
        Ok(comm) => {
            let trimmed = comm.trim();
            // `TASK_COMM_LEN` is 16 bytes including NUL, so `wine64-preloader`
            // (16 chars) is truncated to `wine64-preloade` in `/proc/<pid>/comm`.
            if is_wine_exe_name(trimmed) || trimmed == "wine64-preloade" {
                return Ok(true);
            }
        }
        Err(err) => return Err(PtraceError::from_proc_io(err)),
    }

    Ok(false)
}

/// Stub on non-Linux targets.
#[cfg(not(target_os = "linux"))]
pub fn is_wine_process(_pid: u32) -> Result<bool, PtraceError> {
    Err(PtraceError::Unsupported(
        "is_wine_process requires Linux".into(),
    ))
}

/// Checks whether `[addr, addr + size)` is within `±(i32::MAX - size)` of `target`.
pub(crate) fn is_within_rel32_range(addr: u64, size: u64, target: u64) -> bool {
    if addr.checked_add(size).is_none() {
        return false;
    }
    let max_dist = (i32::MAX as u64).saturating_sub(size);
    addr.abs_diff(target) <= max_dist
}

/// Parses `/proc/<pid>/maps` text and returns up to `max_candidates` page-aligned
/// gap start addresses closest to `target` within `[target - 0x7FFF_0000, target + 0x7FFF_0000]`,
/// bounded above by `max_addr`.
pub fn find_nearby_map_gaps_bounded(
    maps_text: &str,
    target: u64,
    size: u64,
    page_size: u64,
    max_addr: u64,
    max_candidates: usize,
) -> Vec<u64> {
    if size == 0 || page_size == 0 || !page_size.is_power_of_two() || max_candidates == 0 {
        return Vec::new();
    }
    let page_mask = page_size - 1;
    let Some(aligned_size) = size.checked_add(page_mask).map(|v| v & !page_mask) else {
        return Vec::new();
    };
    if aligned_size > NEAR_SEARCH_RADIUS {
        return Vec::new();
    }

    // Never allocate below 64 KiB (`mmap_min_addr`) or above `max_addr`.
    const MIN_USER_ADDR: u64 = 0x10000;

    let low = target.saturating_sub(NEAR_SEARCH_RADIUS).max(MIN_USER_ADDR);
    let low = (low + page_mask) & !page_mask;
    let raw_high = target.saturating_add(NEAR_SEARCH_RADIUS);
    let high = raw_high.min(max_addr) & !page_mask;

    if high <= low || high - low < aligned_size {
        return Vec::new();
    }

    let mut intervals: Vec<(u64, u64)> = Vec::new();
    for line in maps_text.lines() {
        let Some(range_part) = line.split_whitespace().next() else {
            continue;
        };
        let Some((start_hex, end_hex)) = range_part.split_once('-') else {
            continue;
        };
        let (Ok(start), Ok(end)) = (
            u64::from_str_radix(start_hex, 16),
            u64::from_str_radix(end_hex, 16),
        ) else {
            continue;
        };
        if end <= low || start >= high || end <= start {
            continue;
        }
        intervals.push((start.max(low), end.min(high)));
    }
    intervals.sort_unstable();

    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(intervals.len());
    for (start, end) in intervals {
        if let Some(last) = merged.last_mut()
            && start <= last.1
        {
            last.1 = last.1.max(end);
            continue;
        }
        merged.push((start, end));
    }

    let target_aligned = target & !page_mask;
    let mut candidates: Vec<(u64, u64)> = Vec::new();

    let mut push_gap = |raw_start: u64, raw_end: u64| {
        let Some(gap_start) = raw_start.checked_add(page_mask).map(|v| v & !page_mask) else {
            return;
        };
        let gap_end = raw_end & !page_mask;
        if gap_end <= gap_start || gap_end - gap_start < aligned_size {
            return;
        }
        let max_choice = (gap_end - aligned_size) & !page_mask;
        let choice = target_aligned.clamp(gap_start, max_choice) & !page_mask;
        if choice >= gap_start
            && choice
                .checked_add(aligned_size)
                .is_some_and(|e| e <= gap_end)
            && is_within_rel32_range(choice, aligned_size, target)
        {
            candidates.push((choice.abs_diff(target), choice));
        }
    };

    let mut cursor = low;
    for (start, end) in merged {
        if start > cursor {
            push_gap(cursor, start);
        }
        cursor = cursor.max(end);
    }
    if cursor < high {
        push_gap(cursor, high);
    }

    candidates.sort_unstable();
    candidates.dedup_by_key(|&mut (_, addr)| addr);
    candidates
        .into_iter()
        .take(max_candidates)
        .map(|(_, addr)| addr)
        .collect()
}

/// Parses `/proc/<pid>/maps` text and returns up to `max_candidates` page-aligned
/// gap start addresses closest to `target` within `[target - 0x7FFF_0000, target + 0x7FFF_0000]`.
pub fn find_nearby_map_gaps(
    maps_text: &str,
    target: u64,
    size: u64,
    page_size: u64,
    max_candidates: usize,
) -> Vec<u64> {
    // Cap at 47-bit user VA when targeting a standard canonical user-space address.
    const MAX_USER_ADDR_47: u64 = 0x0000_7FFF_FFFF_0000;
    let max_addr = if target <= MAX_USER_ADDR_47 {
        MAX_USER_ADDR_47
    } else {
        u64::MAX
    };
    find_nearby_map_gaps_bounded(maps_text, target, size, page_size, max_addr, max_candidates)
}

/// Preferred location for memory used by 32-bit code. Every address below 4 GiB
/// is reachable there because `rel32` wraps, and Windows programs rarely, if
/// ever, get memory this high from Wine.
const HIGH_32: u64 = 0xE000_0000;
const HIGH_32_START: u64 = 0x8000_0000;
const HIGH_32_END: u64 = 0xFFF0_0000;

/// Finds room for a 32-bit allocation inside address space that Wine's WoW64
/// loader reserved above 2 GiB (`---p`, anonymous) and does not use.
fn find_reserved_32(maps_text: &str, size: u64, page_size: u64) -> Option<u64> {
    reserved_32(maps_text)
        .filter(|&(start, end)| end - start >= size)
        .map(|(start, end)| (HIGH_32 & !(page_size - 1)).clamp(start, end - size))
        .min_by_key(|addr| addr.abs_diff(HIGH_32))
}

fn reserved_32(maps_text: &str) -> impl Iterator<Item = (u64, u64)> + '_ {
    maps_text.lines().filter_map(|line| {
        let mut fields = line.split_whitespace();
        let (start, end) = fields.next()?.split_once('-')?;
        let start = u64::from_str_radix(start, 16).ok()?.max(HIGH_32_START);
        let end = u64::from_str_radix(end, 16).ok()?.min(HIGH_32_END);
        let anonymous =
            fields.next()? == "---p" && fields.nth(2)? == "0" && fields.next().is_none();
        (anonymous && start < end).then_some((start, end))
    })
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod imp {
    use std::cell::Cell;
    use std::collections::{BTreeMap, HashSet};
    use std::time::{Duration, Instant};

    use crate::error::PtraceError;
    use crate::lock::PidGuard;
    use crate::remote::{
        CodePatch, HIGH_32, HIGH_32_END, HIGH_32_START, MAX_REMOTE_SIZE, MemProt, THREAD_RUNNING,
        THREAD_STARTED, find_nearby_map_gaps, find_nearby_map_gaps_bounded, find_reserved_32,
        is_wine_process, is_within_rel32_range, reserved_32,
    };
    use crate::sys::{
        self, SudConfig, WaitOutcome, await_stop, pending_delivery_signal, ptrace_cont,
        ptrace_detach, ptrace_get_sud, ptrace_getregs, ptrace_interrupt, ptrace_peekdata,
        ptrace_peektext, ptrace_pokedata, ptrace_poketext, ptrace_seize, ptrace_set_sud,
        ptrace_setregs, waitpid_tid_nohang,
    };

    const STOP_TIMEOUT: Duration = Duration::from_millis(1000);
    const TEARDOWN_STOP_TIMEOUT: Duration = Duration::from_secs(3);
    const MAX_THREADS: usize = 65_536;
    const MAX_GAP_ATTEMPTS: usize = 8;
    const CS_X86_64: u64 = 0x33;
    const CS_I386: u64 = 0x23;
    const WINE_WOW64_LIMIT: u64 = 0x1_0000_0000;
    const WINE_WOW64_MAX_ADDR: u64 = 0x7FFE_0000;
    const SYSCALL_INT3_BYTES: u64 = 0x00cc_050f; // `syscall; int3` (0f 05 cc)
    const INT80_INT3_BYTES: u64 = 0x00cc_80cd; // `int 0x80; int3` (cd 80 cc)
    const SYSCALL_INT3_MASK: u64 = 0x00ff_ffff;

    fn prot_to_libc(prot: MemProt) -> u64 {
        let mut flags = 0i32;
        if prot.read {
            flags |= libc::PROT_READ;
        }
        if prot.write {
            flags |= libc::PROT_WRITE;
        }
        if prot.exec {
            flags |= libc::PROT_EXEC;
        }
        flags as u64
    }

    fn validate_target_pid(pid: u32) -> Result<(), PtraceError> {
        if pid == 0 {
            return Err(PtraceError::InvalidArgument(
                "target pid must be non-zero".into(),
            ));
        }
        if pid == std::process::id() {
            return Err(PtraceError::InvalidArgument(
                "cannot ptrace self process".into(),
            ));
        }
        Ok(())
    }

    fn validate_size_and_align(size: usize, page_size: u64) -> Result<u64, PtraceError> {
        if size == 0 || size > MAX_REMOTE_SIZE {
            return Err(PtraceError::InvalidArgument(format!(
                "size {size} out of bounds (1..={MAX_REMOTE_SIZE})"
            )));
        }
        let mask = page_size - 1;
        let aligned = (size as u64)
            .checked_add(mask)
            .map(|v| v & !mask)
            .ok_or_else(|| PtraceError::InvalidArgument("size overflow".into()))?;
        if aligned > MAX_REMOTE_SIZE as u64 {
            return Err(PtraceError::InvalidArgument(format!(
                "page-aligned size {aligned} exceeds {MAX_REMOTE_SIZE}"
            )));
        }
        Ok(aligned)
    }

    fn validate_page_aligned_range(
        address: u64,
        size: usize,
        page_size: u64,
    ) -> Result<u64, PtraceError> {
        if address == 0 {
            return Err(PtraceError::InvalidArgument(
                "address must be non-zero".into(),
            ));
        }
        if address & (page_size - 1) != 0 {
            return Err(PtraceError::InvalidArgument(format!(
                "address {address:#x} is not aligned to page size {page_size}"
            )));
        }
        let aligned_size = validate_size_and_align(size, page_size)?;
        if address.checked_add(aligned_size).is_none() {
            return Err(PtraceError::InvalidArgument(
                "address + size overflows u64".into(),
            ));
        }
        Ok(aligned_size)
    }

    fn enumerate_task_tids(pid: u32) -> Result<Vec<u32>, PtraceError> {
        let dir =
            std::fs::read_dir(format!("/proc/{pid}/task")).map_err(PtraceError::from_proc_io)?;
        let mut tids = Vec::new();
        for entry in dir {
            let Ok(entry) = entry else {
                continue;
            };
            if let Some(name) = entry.file_name().to_str()
                && let Ok(tid) = name.parse::<u32>()
                && tid > 0
            {
                tids.push(tid);
            }
        }
        Ok(tids)
    }

    struct StoppedThread {
        tid: u32,
        stopped: Cell<bool>,
        delivery_signal: Cell<libc::c_int>,
    }

    #[derive(Clone, Copy)]
    struct ThreadSlot<'a> {
        tid: u32,
        /// Stopped in 32-bit code, where only `int 0x80` is available.
        compat: bool,
        stopped: &'a Cell<bool>,
        delivery_signal: &'a Cell<libc::c_int>,
    }

    /// RAII guard that seizes and stops every thread of `pid` using a fixed-point
    /// `/proc/<pid>/task` scan, and unconditionally detaches every seized thread
    /// (preserving pending non-ptrace delivery signals) on drop.
    ///
    /// Note: Linux `PTRACE_DETACH` requires a ptrace-stopped tracee. During
    /// teardown, all non-stopped threads receive `PTRACE_INTERRUPT` in parallel
    /// and are polled under a shared [`TEARDOWN_STOP_TIMEOUT`] deadline; any
    /// thread stuck in uninterruptible sleep (`D`-state) past
    /// [`TEARDOWN_STOP_TIMEOUT`] cannot be detached by the kernel until it
    /// leaves `D`-state.
    ///
    /// Field order matters: `Drop::drop` detaches all threads first, and then
    /// Rust drops `_pid_guard` to release the in-process PID lock.
    struct StopAllGuard {
        leader: u32,
        leader_seized: bool,
        leader_stopped: Cell<bool>,
        leader_delivery_signal: Cell<libc::c_int>,
        /// Set if injected `syscall; int3` bytes could not be restored, forcing
        /// `SIGSTOP` on BOTH the leader and every worker on detach so no thread
        /// can resume and execute un-restored injected instructions.
        code_corrupted: Cell<bool>,
        workers: Vec<StoppedThread>,
        _pid_guard: PidGuard,
    }

    impl StopAllGuard {
        fn acquire(pid: u32) -> Result<Self, PtraceError> {
            validate_target_pid(pid)?;
            let pid_guard = PidGuard::acquire(pid, "StopAll")?;
            let mut guard = Self {
                leader: pid,
                leader_seized: false,
                leader_stopped: Cell::new(false),
                leader_delivery_signal: Cell::new(0),
                code_corrupted: Cell::new(false),
                workers: Vec::new(),
                _pid_guard: pid_guard,
            };

            ptrace_seize(pid, 0)?;
            guard.leader_seized = true;
            ptrace_interrupt(pid)?;
            let status = await_stop(pid, STOP_TIMEOUT)?;
            guard.leader_stopped.set(true);
            guard
                .leader_delivery_signal
                .set(pending_delivery_signal(status));

            let mut seen: HashSet<u32> = HashSet::new();
            seen.insert(pid);

            loop {
                let tids = enumerate_task_tids(pid)?;
                let mut pending: Vec<usize> = Vec::new();
                for tid in tids {
                    if !seen.insert(tid) {
                        continue;
                    }
                    if guard.workers.len() >= MAX_THREADS {
                        return Err(PtraceError::InvalidArgument(format!(
                            "process {pid} exceeds maximum thread limit ({MAX_THREADS})"
                        )));
                    }
                    match ptrace_seize(tid, 0) {
                        Ok(()) => {}
                        Err(PtraceError::ProcessExited) => continue,
                        Err(e) => return Err(e),
                    }
                    // Register immediately so Drop ALWAYS detaches if interrupt/wait fails.
                    let idx = guard.workers.len();
                    guard.workers.push(StoppedThread {
                        tid,
                        stopped: Cell::new(false),
                        delivery_signal: Cell::new(0),
                    });

                    match ptrace_interrupt(tid) {
                        Ok(()) => pending.push(idx),
                        Err(PtraceError::ProcessExited) => {
                            let _ = waitpid_tid_nohang(tid);
                            guard.workers.pop();
                        }
                        Err(e) => return Err(e),
                    }
                }
                if pending.is_empty() {
                    break;
                }
                // Wait for all newly interrupted threads concurrently under one
                // shared deadline instead of serializing per-thread stop waits.
                let deadline = Instant::now() + STOP_TIMEOUT;
                let mut exited: Vec<usize> = Vec::new();
                while !pending.is_empty() {
                    let mut progress = false;
                    let mut i = 0;
                    while i < pending.len() {
                        let idx = pending[i];
                        let tid = guard.workers[idx].tid;
                        match waitpid_tid_nohang(tid) {
                            Ok(WaitOutcome::Stopped(st)) => {
                                guard.workers[idx].stopped.set(true);
                                guard.workers[idx]
                                    .delivery_signal
                                    .set(pending_delivery_signal(st));
                                pending.swap_remove(i);
                                progress = true;
                            }
                            Ok(WaitOutcome::Exited) | Err(PtraceError::ProcessExited) => {
                                exited.push(idx);
                                pending.swap_remove(i);
                                progress = true;
                            }
                            Ok(WaitOutcome::StillRunning) => {
                                i += 1;
                            }
                            Err(e) => return Err(e),
                        }
                    }
                    if !pending.is_empty() && !progress {
                        let now = Instant::now();
                        if now >= deadline {
                            return Err(PtraceError::Timeout);
                        }
                        let rem = deadline.saturating_duration_since(now);
                        std::thread::sleep(rem.min(Duration::from_micros(200)));
                    }
                }
                exited.sort_unstable_by(|a, b| b.cmp(a));
                for idx in exited {
                    guard.workers.remove(idx);
                }
            }

            Ok(guard)
        }

        fn all_tids(&self) -> impl Iterator<Item = u32> + '_ {
            std::iter::once(self.leader).chain(self.workers.iter().map(|w| w.tid))
        }

        /// Selects a stopped thread currently executing in 64-bit long mode
        /// (`CS == 0x33`), preferring `leader` and falling back to the first
        /// stopped worker with `CS == 0x33`.
        fn select_x64_thread(&self) -> Result<ThreadSlot<'_>, PtraceError> {
            self.find_thread(CS_X86_64)?.ok_or_else(|| {
                PtraceError::Unsupported(
                    "target process has no 64-bit (CS=0x33) thread for x86-64 remote syscalls"
                        .into(),
                )
            })
        }

        /// A thread able to run syscalls on `[.., end)`. Threads in 32-bit code
        /// only reach the first 4 GiB, which is all a 32-bit process has.
        fn select_thread_for(&self, end: u64) -> Result<ThreadSlot<'_>, PtraceError> {
            if end <= WINE_WOW64_LIMIT
                && self.find_thread(CS_X86_64)?.is_none()
                && let Some(thread) = self.find_thread(CS_I386)?
            {
                return Ok(thread);
            }
            self.select_x64_thread()
        }

        fn find_thread(&self, cs: u64) -> Result<Option<ThreadSlot<'_>>, PtraceError> {
            let leader = (self.leader_seized && self.leader_stopped.get()).then_some(ThreadSlot {
                tid: self.leader,
                compat: cs == CS_I386,
                stopped: &self.leader_stopped,
                delivery_signal: &self.leader_delivery_signal,
            });
            let workers = self.workers.iter().filter(|w| w.stopped.get());
            let workers = workers.map(|worker| ThreadSlot {
                tid: worker.tid,
                compat: cs == CS_I386,
                stopped: &worker.stopped,
                delivery_signal: &worker.delivery_signal,
            });
            for thread in leader.into_iter().chain(workers) {
                if ptrace_getregs(thread.tid)?.cs == cs {
                    return Ok(Some(thread));
                }
            }
            Ok(None)
        }

        fn ensure_no_rip_in_ranges(&self, ranges: &[(u64, u64)]) -> Result<(), PtraceError> {
            for tid in self.all_tids() {
                let regs = ptrace_getregs(tid)?;
                let rip = regs.rip;
                for &(start, end) in ranges {
                    if rip >= start && rip < end {
                        return Err(PtraceError::Busy(format!(
                            "thread {tid} RIP {rip:#x} is inside guarded range {start:#x}..{end:#x}"
                        )));
                    }
                }
            }
            Ok(())
        }
    }

    impl Drop for StopAllGuard {
        fn drop(&mut self) {
            // Track indices of threads that still need to stop: `None` = leader,
            // `Some(idx)` = `self.workers[idx]`.
            let mut pending: Vec<Option<usize>> = Vec::new();

            // Phase 1: Reap any already-queued stops and send `PTRACE_INTERRUPT`
            // in parallel to every non-stopped thread.
            if self.leader_seized && !self.leader_stopped.get() {
                match waitpid_tid_nohang(self.leader) {
                    Ok(WaitOutcome::Stopped(st)) => {
                        self.leader_stopped.set(true);
                        if self.leader_delivery_signal.get() == 0 {
                            self.leader_delivery_signal.set(pending_delivery_signal(st));
                        }
                    }
                    Ok(WaitOutcome::StillRunning) => {
                        if ptrace_interrupt(self.leader).is_ok() {
                            pending.push(None);
                        }
                    }
                    Ok(WaitOutcome::Exited) | Err(_) => {}
                }
            }

            for (idx, worker) in self.workers.iter().enumerate() {
                if !worker.stopped.get() {
                    match waitpid_tid_nohang(worker.tid) {
                        Ok(WaitOutcome::Stopped(st)) => {
                            worker.stopped.set(true);
                            if worker.delivery_signal.get() == 0 {
                                worker.delivery_signal.set(pending_delivery_signal(st));
                            }
                        }
                        Ok(WaitOutcome::StillRunning) => {
                            if ptrace_interrupt(worker.tid).is_ok() {
                                pending.push(Some(idx));
                            }
                        }
                        Ok(WaitOutcome::Exited) | Err(_) => {}
                    }
                }
            }

            // Phase 2: Poll all pending threads under a shared `TEARDOWN_STOP_TIMEOUT`
            // deadline, doing one final non-blocking pass before giving up on any
            // thread stuck in uninterruptible sleep (`D`-state).
            if !pending.is_empty() {
                let deadline = Instant::now() + TEARDOWN_STOP_TIMEOUT;
                let poll_pending = |pending: &mut Vec<Option<usize>>,
                                    leader: u32,
                                    leader_stopped: &Cell<bool>,
                                    leader_delivery_signal: &Cell<libc::c_int>,
                                    workers: &[StoppedThread]| {
                    pending.retain(|entry| {
                        let tid = match *entry {
                            None => leader,
                            Some(idx) => workers[idx].tid,
                        };
                        match waitpid_tid_nohang(tid) {
                            Ok(WaitOutcome::StillRunning) => true,
                            Ok(WaitOutcome::Stopped(st)) => {
                                match *entry {
                                    None => {
                                        leader_stopped.set(true);
                                        if leader_delivery_signal.get() == 0 {
                                            leader_delivery_signal.set(pending_delivery_signal(st));
                                        }
                                    }
                                    Some(idx) => {
                                        workers[idx].stopped.set(true);
                                        if workers[idx].delivery_signal.get() == 0 {
                                            workers[idx]
                                                .delivery_signal
                                                .set(pending_delivery_signal(st));
                                        }
                                    }
                                }
                                false
                            }
                            Ok(WaitOutcome::Exited) | Err(_) => false,
                        }
                    });
                };

                loop {
                    poll_pending(
                        &mut pending,
                        self.leader,
                        &self.leader_stopped,
                        &self.leader_delivery_signal,
                        &self.workers,
                    );
                    if pending.is_empty() {
                        break;
                    }
                    if Instant::now() >= deadline {
                        // One final non-blocking pass before giving up on D-state threads.
                        poll_pending(
                            &mut pending,
                            self.leader,
                            &self.leader_stopped,
                            &self.leader_delivery_signal,
                            &self.workers,
                        );
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }

            // Phase 3: Detach every stopped thread. If injected code could not be
            // restored, force `SIGSTOP` on BOTH leader AND every worker so no
            // thread can resume and execute un-restored `syscall; int3`.
            let force_sigstop = self.code_corrupted.get();
            if self.leader_seized && self.leader_stopped.get() {
                let sig = if force_sigstop {
                    libc::SIGSTOP
                } else {
                    self.leader_delivery_signal.get()
                };
                let _ = ptrace_detach(self.leader, sig);
            }
            for worker in self.workers.iter().rev() {
                if worker.stopped.get() {
                    let sig = if force_sigstop {
                        libc::SIGSTOP
                    } else {
                        worker.delivery_signal.get()
                    };
                    let _ = ptrace_detach(worker.tid, sig);
                }
            }
        }
    }

    /// RAII guard for Linux 6.4+ Syscall User Dispatch (SUD).
    /// Queries `PTRACE_GET_SUD` on the chosen `CS == 0x33` thread, disables SUD
    /// if active, and ALWAYS restores it on drop (setting `SIGSTOP` on that
    /// thread's delivery signal if restore fails).
    struct SudGuard<'a> {
        thread: ThreadSlot<'a>,
        saved: SudConfig,
        changed: bool,
    }

    impl<'a> SudGuard<'a> {
        fn disable_if_active(thread: ThreadSlot<'a>) -> Result<Self, PtraceError> {
            let saved = ptrace_get_sud(thread.tid)?;
            let mut changed = false;
            if saved.mode != 0 {
                let disabled = SudConfig::default();
                ptrace_set_sud(thread.tid, &disabled)?;
                changed = true;
            }
            Ok(Self {
                thread,
                saved,
                changed,
            })
        }

        fn restore(&mut self) -> Result<(), PtraceError> {
            if !self.changed {
                return Ok(());
            }
            self.changed = false;
            if let Err(err) = ptrace_set_sud(self.thread.tid, &self.saved) {
                self.thread.delivery_signal.set(libc::SIGSTOP);
                return Err(err);
            }
            Ok(())
        }
    }

    impl Drop for SudGuard<'_> {
        fn drop(&mut self) {
            if self.changed {
                self.changed = false;
                if ptrace_set_sud(self.thread.tid, &self.saved).is_err() {
                    self.thread.delivery_signal.set(libc::SIGSTOP);
                }
            }
        }
    }

    /// Translate the few memory syscalls used here to their `int 0x80` form.
    fn i386_syscall(nr: i64, mut args: [u64; 6]) -> Result<(u64, [u64; 6]), PtraceError> {
        let nr = match nr {
            // `mmap2` takes the offset in pages. Only anonymous memory is mapped.
            libc::SYS_mmap if args[5] == 0 => 192,
            libc::SYS_munmap => 91,
            libc::SYS_mprotect => 125,
            _ => {
                return Err(PtraceError::Unsupported(format!(
                    "syscall {nr} has no 32-bit equivalent here"
                )));
            }
        };
        for arg in &mut args {
            *arg &= 0xffff_ffff;
        }
        Ok((nr, args))
    }

    /// RAII guard for injecting and running a single remote syscall on the
    /// chosen stopped thread while all other threads remain stopped.
    /// Unconditionally restores the saved 8 bytes at `inject_addr` (`rip & !7`)
    /// and `user_regs_struct`.
    struct SyscallGuard<'a> {
        stop: &'a StopAllGuard,
        thread: ThreadSlot<'a>,
        saved_regs: libc::user_regs_struct,
        inject_addr: u64,
        /// Where the injected code stops at its own `int3`.
        trap: u64,
        original_word: u64,
        code_patched: bool,
        regs_modified: bool,
    }

    impl<'a> SyscallGuard<'a> {
        fn execute(
            stop: &'a StopAllGuard,
            thread: ThreadSlot<'a>,
            _sud: &SudGuard<'a>,
            nr: i64,
            args: [u64; 6],
        ) -> Result<u64, PtraceError> {
            let saved_regs = ptrace_getregs(thread.tid)?;
            // 8-byte align down so `[inject_addr, inject_addr + 8)` is strictly
            // inside the same mapped executable page as `saved_regs.rip` and can
            // never cross into an unmapped adjacent page.
            let inject_addr = saved_regs.rip & !7;
            let original_word = ptrace_peektext(thread.tid, inject_addr)?;

            let mut guard = Self {
                stop,
                thread,
                saved_regs,
                inject_addr,
                trap: inject_addr + 3,
                original_word,
                code_patched: false,
                regs_modified: false,
            };

            let code = if thread.compat {
                INT80_INT3_BYTES
            } else {
                SYSCALL_INT3_BYTES
            };
            let injected = (original_word & !SYSCALL_INT3_MASK) | code;
            ptrace_poketext(thread.tid, inject_addr, injected)?;
            guard.code_patched = true;

            let mut regs = saved_regs;
            regs.rip = inject_addr;
            regs.orig_rax = u64::MAX;
            if thread.compat {
                let (nr, args) = i386_syscall(nr, args)?;
                regs.rax = nr;
                regs.rbx = args[0];
                regs.rcx = args[1];
                regs.rdx = args[2];
                regs.rsi = args[3];
                regs.rdi = args[4];
                regs.rbp = args[5];
            } else {
                regs.rax = nr as u64;
                regs.rdi = args[0];
                regs.rsi = args[1];
                regs.rdx = args[2];
                regs.r10 = args[3];
                regs.r8 = args[4];
                regs.r9 = args[5];
            }
            ptrace_setregs(thread.tid, &regs)?;
            guard.regs_modified = true;

            let raw_ret = guard.run_to_trap()?;

            // Explicit restore so any restore error is surfaced immediately.
            guard.restore()?;

            // 32-bit results may lack a sign extension, or be valid addresses
            // above 2 GiB. Only the last page holds error codes.
            let raw_ret = match raw_ret as u32 {
                _ if !thread.compat => raw_ret,
                low if low > 0xffff_f000 => i64::from(low as i32),
                low => i64::from(low),
            };

            if (-4095..0).contains(&raw_ret) {
                Err(PtraceError::from_errno((-raw_ret) as i32))
            } else {
                Ok(raw_ret as u64)
            }
        }

        /// Resume the thread until it reaches our `int3`, and return `rax`.
        fn run_to_trap(&self) -> Result<i64, PtraceError> {
            let thread = self.thread;
            ptrace_cont(thread.tid, 0)?;
            thread.stopped.set(false);

            let deadline = std::time::Instant::now() + STOP_TIMEOUT;
            loop {
                match waitpid_tid_nohang(thread.tid)? {
                    WaitOutcome::StillRunning => {
                        if std::time::Instant::now() >= deadline {
                            return Err(PtraceError::Timeout);
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    WaitOutcome::Exited => return Err(PtraceError::ProcessExited),
                    WaitOutcome::Stopped(status) => {
                        thread.stopped.set(true);
                        let event = (status >> 16) & 0xffff;
                        let sig = libc::WSTOPSIG(status);
                        let held = thread.delivery_signal.get();
                        let pausing = event == 0
                            && sys::is_group_stop_signal(sig)
                            && (held == 0 || sys::is_group_stop_signal(held));
                        if event == libc::PTRACE_EVENT_STOP || pausing {
                            // Delayed PTRACE_INTERRUPT stop, or a pause of the game that
                            // took or takes effect now: resume to hit `syscall; int3`.
                            // The pause is passed on when detaching.
                            let pause = pending_delivery_signal(status);
                            if pause != 0 && held == 0 {
                                thread.delivery_signal.set(pause);
                            }
                            if std::time::Instant::now() >= deadline {
                                return Err(PtraceError::Timeout);
                            }
                            ptrace_cont(thread.tid, 0)?;
                            thread.stopped.set(false);
                            continue;
                        }
                        if event != 0 || sig != libc::SIGTRAP {
                            let sig_to_deliver = pending_delivery_signal(status);
                            if sig_to_deliver != 0 && thread.delivery_signal.get() == 0 {
                                thread.delivery_signal.set(sig_to_deliver);
                            }
                            // The signal may have come between the system call and
                            // `int3`. The call then took effect, unless the kernel
                            // wants to repeat it (ERESTARTSYS and its variants).
                            let regs = ptrace_getregs(thread.tid)?;
                            let result = if thread.compat {
                                i64::from(regs.rax as i32)
                            } else {
                                regs.rax as i64
                            };
                            if regs.rip == self.trap - 1 && !(-516..=-512).contains(&result) {
                                return Ok(regs.rax as i64);
                            }
                            return Err(PtraceError::from_errno(libc::EINTR));
                        }
                        let after = ptrace_getregs(thread.tid)?;
                        if after.rip != self.trap {
                            return Err(PtraceError::Io(std::io::Error::other(format!(
                                "unexpected SIGTRAP RIP {:#x} during remote syscall (expected {:#x})",
                                after.rip, self.trap
                            ))));
                        }
                        return Ok(after.rax as i64);
                    }
                }
            }
        }

        fn restore(&mut self) -> Result<(), PtraceError> {
            let mut first_err: Option<PtraceError> = None;

            if !self.thread.stopped.get() {
                if let Err(e) = ptrace_interrupt(self.thread.tid) {
                    if !matches!(e, PtraceError::ProcessExited) {
                        self.thread.delivery_signal.set(libc::SIGSTOP);
                        if self.code_patched {
                            self.stop.code_corrupted.set(true);
                        }
                    }
                    return Err(e);
                }
                match await_stop(self.thread.tid, TEARDOWN_STOP_TIMEOUT) {
                    Ok(st) => {
                        self.thread.stopped.set(true);
                        let event = (st >> 16) & 0xffff;
                        let sig = libc::WSTOPSIG(st);
                        // If our injected `int3` fired right before `PTRACE_INTERRUPT`
                        // landed, swallow our own SIGTRAP instead of forwarding it to
                        // the tracee on detach.
                        let is_own_trap = event == 0
                            && sig == libc::SIGTRAP
                            && ptrace_getregs(self.thread.tid)
                                .is_ok_and(|r| r.rip >= self.inject_addr && r.rip <= self.trap);
                        if !is_own_trap && self.thread.delivery_signal.get() == 0 {
                            self.thread.delivery_signal.set(pending_delivery_signal(st));
                        }
                    }
                    Err(e) => {
                        if !matches!(e, PtraceError::ProcessExited) {
                            self.thread.delivery_signal.set(libc::SIGSTOP);
                            if self.code_patched {
                                self.stop.code_corrupted.set(true);
                            }
                        }
                        return Err(e);
                    }
                }
            }

            if self.code_patched {
                self.code_patched = false;
                if let Err(e) =
                    ptrace_poketext(self.thread.tid, self.inject_addr, self.original_word)
                {
                    if !matches!(e, PtraceError::ProcessExited) {
                        self.thread.delivery_signal.set(libc::SIGSTOP);
                        self.stop.code_corrupted.set(true);
                    }
                    first_err = Some(e);
                }
            }
            if self.regs_modified {
                self.regs_modified = false;
                if let Err(e) = ptrace_setregs(self.thread.tid, &self.saved_regs) {
                    if !matches!(e, PtraceError::ProcessExited) {
                        self.thread.delivery_signal.set(libc::SIGSTOP);
                    }
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
            match first_err {
                Some(e) => Err(e),
                None => Ok(()),
            }
        }
    }

    impl Drop for SyscallGuard<'_> {
        fn drop(&mut self) {
            if self.code_patched || self.regs_modified {
                let _ = self.restore();
            }
        }
    }

    fn try_mmap_gaps(
        stop: &StopAllGuard,
        thread: ThreadSlot<'_>,
        sud: &SudGuard<'_>,
        candidates: &[u64],
        aligned_size: u64,
        prot_flags: u64,
    ) -> Result<Option<u64>, PtraceError> {
        let fixed_flags =
            (libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE) as u64;
        for &candidate in candidates {
            match SyscallGuard::execute(
                stop,
                thread,
                sud,
                libc::SYS_mmap,
                [
                    candidate,
                    aligned_size,
                    prot_flags,
                    fixed_flags,
                    u64::MAX,
                    0,
                ],
            ) {
                Ok(mapped) if mapped == candidate => return Ok(Some(mapped)),
                Ok(mapped) => {
                    let _ = SyscallGuard::execute(
                        stop,
                        thread,
                        sud,
                        libc::SYS_munmap,
                        [mapped, aligned_size, 0, 0, 0, 0],
                    );
                }
                Err(PtraceError::Io(ref e)) if e.raw_os_error() == Some(libc::EEXIST) => {
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(None)
    }

    pub(super) fn remote_mmap(
        pid: u32,
        size: usize,
        near: Option<u64>,
        prot: MemProt,
    ) -> Result<u64, PtraceError> {
        validate_target_pid(pid)?;
        let page = sys::page_size()?;
        let aligned_size = validate_size_and_align(size, page)?;
        let is_wine = is_wine_process(pid)?;

        let stop = StopAllGuard::acquire(pid)?;
        let thread = stop.select_x64_thread()?;
        let prot_flags = prot_to_libc(prot);

        if is_wine && let Some(target) = near {
            let maps_text = std::fs::read_to_string(format!("/proc/{pid}/maps"))
                .map_err(PtraceError::from_proc_io)?;
            let is_wow64_target = target < WINE_WOW64_LIMIT;
            let candidates = if is_wow64_target {
                find_nearby_map_gaps_bounded(
                    &maps_text,
                    target,
                    aligned_size,
                    page,
                    WINE_WOW64_MAX_ADDR,
                    MAX_GAP_ATTEMPTS,
                )
            } else {
                find_nearby_map_gaps(&maps_text, target, aligned_size, page, MAX_GAP_ATTEMPTS)
            };

            if candidates.is_empty() {
                if is_wow64_target {
                    return Err(PtraceError::Unsupported(
                        "no free unmapped gap in 32-bit Wine/WoW64 address space (Wine pre-reserves <2 GiB with PROT_NONE)".into(),
                    ));
                }
                return Err(PtraceError::from_errno(libc::ENOMEM));
            }

            let mut sud = SudGuard::disable_if_active(thread)?;
            let found = try_mmap_gaps(&stop, thread, &sud, &candidates, aligned_size, prot_flags);
            sud.restore()?;
            return match found? {
                Some(addr) => Ok(addr),
                None if is_wow64_target => Err(PtraceError::Unsupported(
                    "no free unmapped gap in 32-bit Wine/WoW64 address space (Wine pre-reserves <2 GiB with PROT_NONE)".into(),
                )),
                None => Err(PtraceError::from_errno(libc::ENOMEM)),
            };
        }

        let mut sud = SudGuard::disable_if_active(thread)?;
        let base_flags = (libc::MAP_PRIVATE | libc::MAP_ANONYMOUS) as u64;
        let hint = near.map(|t| t & !(page - 1)).unwrap_or(0);

        let result = (|| -> Result<u64, PtraceError> {
            let initial = SyscallGuard::execute(
                &stop,
                thread,
                &sud,
                libc::SYS_mmap,
                [hint, aligned_size, prot_flags, base_flags, u64::MAX, 0],
            )?;

            match near {
                None => Ok(initial),
                Some(target) if is_within_rel32_range(initial, aligned_size, target) => Ok(initial),
                Some(target) => {
                    // Immediately unmap the out-of-range allocation before searching gaps.
                    SyscallGuard::execute(
                        &stop,
                        thread,
                        &sud,
                        libc::SYS_munmap,
                        [initial, aligned_size, 0, 0, 0, 0],
                    )?;

                    let maps_text = std::fs::read_to_string(format!("/proc/{pid}/maps"))
                        .map_err(PtraceError::from_proc_io)?;
                    let candidates = find_nearby_map_gaps(
                        &maps_text,
                        target,
                        aligned_size,
                        page,
                        MAX_GAP_ATTEMPTS,
                    );

                    try_mmap_gaps(&stop, thread, &sud, &candidates, aligned_size, prot_flags)?
                        .ok_or_else(|| PtraceError::from_errno(libc::ENOMEM))
                }
            }
        })();

        sud.restore()?;
        result
    }

    pub(super) fn remote_mmap32(pid: u32, size: usize, prot: MemProt) -> Result<u64, PtraceError> {
        validate_target_pid(pid)?;
        let page = sys::page_size()?;
        let aligned_size = validate_size_and_align(size, page)?;
        let is_wine = is_wine_process(pid)?;

        let stop = StopAllGuard::acquire(pid)?;
        let thread = stop.select_thread_for(WINE_WOW64_LIMIT)?;
        let maps_text = std::fs::read_to_string(format!("/proc/{pid}/maps"))
            .map_err(PtraceError::from_proc_io)?;
        let gaps = find_nearby_map_gaps_bounded(
            &maps_text,
            HIGH_32,
            aligned_size,
            page,
            HIGH_32_END,
            MAX_GAP_ATTEMPTS,
        );
        // Wine hands out free space below 2 GiB itself, so prefer its unused
        // reservation above. No thread runs meanwhile, so `maps` stays true.
        let (high, low): (Vec<u64>, Vec<u64>) = gaps.iter().partition(|&&a| a >= HIGH_32_START);
        let reserved = is_wine
            .then(|| find_reserved_32(&maps_text, aligned_size, page))
            .flatten();

        let mut sud = SudGuard::disable_if_active(thread)?;
        let result = (|| -> Result<Option<u64>, PtraceError> {
            let flags = prot_to_libc(prot);
            if let Some(found) = try_mmap_gaps(&stop, thread, &sud, &high, aligned_size, flags)? {
                return Ok(Some(found));
            }
            if let Some(address) = reserved {
                return map_fixed(&stop, thread, &sud, address, aligned_size, flags, 0).map(Some);
            }
            try_mmap_gaps(&stop, thread, &sud, &low, aligned_size, flags)
        })();
        sud.restore()?;
        result?.ok_or_else(|| PtraceError::from_errno(libc::ENOMEM))
    }

    /// Replace whatever is mapped at `address` with fresh anonymous memory.
    fn map_fixed(
        stop: &StopAllGuard,
        thread: ThreadSlot<'_>,
        sud: &SudGuard<'_>,
        address: u64,
        size: u64,
        prot: u64,
        extra_flags: libc::c_int,
    ) -> Result<u64, PtraceError> {
        let flags =
            (libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED | extra_flags) as u64;
        let args = [address, size, prot, flags, u64::MAX, 0];
        SyscallGuard::execute(stop, thread, sud, libc::SYS_mmap, args)
    }

    pub(super) fn remote_munmap(pid: u32, address: u64, size: usize) -> Result<(), PtraceError> {
        validate_target_pid(pid)?;
        let page = sys::page_size()?;
        let aligned_size = validate_page_aligned_range(address, size, page)?;

        let stop = StopAllGuard::acquire(pid)?;
        let end = address + aligned_size;
        let thread = stop.select_thread_for(end)?;
        stop.ensure_no_rip_in_ranges(&[(address, end)])?;

        // Give the range back to Wine's reservation instead of leaving a hole
        // that Wine still believes to own.
        let reserved = address >= HIGH_32_START
            && end <= HIGH_32_END
            && is_wine_process(pid)?
            && reserved_32(
                &std::fs::read_to_string(format!("/proc/{pid}/maps"))
                    .map_err(PtraceError::from_proc_io)?,
            )
            .next()
            .is_some();

        let mut sud = SudGuard::disable_if_active(thread)?;
        let res = if reserved {
            let (none, lazy) = (libc::PROT_NONE as u64, libc::MAP_NORESERVE);
            map_fixed(&stop, thread, &sud, address, aligned_size, none, lazy)
        } else {
            SyscallGuard::execute(
                &stop,
                thread,
                &sud,
                libc::SYS_munmap,
                [address, aligned_size, 0, 0, 0, 0],
            )
        };
        sud.restore()?;
        res.map(|_| ())
    }

    pub(super) fn remote_mprotect(
        pid: u32,
        address: u64,
        size: usize,
        prot: MemProt,
    ) -> Result<(), PtraceError> {
        validate_target_pid(pid)?;
        let page = sys::page_size()?;
        let aligned_size = validate_page_aligned_range(address, size, page)?;

        let stop = StopAllGuard::acquire(pid)?;
        let thread = stop.select_thread_for(address + aligned_size)?;
        if !prot.exec {
            stop.ensure_no_rip_in_ranges(&[(address, address + aligned_size)])?;
        }
        let mut sud = SudGuard::disable_if_active(thread)?;
        let res = SyscallGuard::execute(
            &stop,
            thread,
            &sud,
            libc::SYS_mprotect,
            [address, aligned_size, prot_to_libc(prot), 0, 0, 0],
        );
        sud.restore()?;
        res.map(|_| ())
    }

    /// Offsets inside the memory block of a started thread.
    const THREAD_MASK: u64 = 0xF0;
    /// Thread storage: zeroed variables below, glibc's thread header above.
    const THREAD_TLS: u64 = 0x8000;
    const MIN_THREAD_BLOCK: usize = 0x1_0000;

    /// The parent stops at `int3`; the child blocks all signals (the game's
    /// handlers do not know this thread), calls `entry` and exits.
    fn thread_code(entry: u64) -> Vec<u8> {
        let mut code = vec![
            0x0F, 0x05, // syscall (clone)
            0x48, 0x85, 0xC0, // test rax,rax
            0x74, 0x01, // jz child
            0xCC, // int3
            0xB8, 0x0E, 0, 0, 0, // child: mov eax,rt_sigprocmask
            0x31, 0xFF, // xor edi,edi (SIG_BLOCK)
            0x48, 0x8D, 0x35, 0, 0, 0, 0, // lea rsi,[mask]
            0x31, 0xD2, // xor edx,edx
            0x41, 0xBA, 0x08, 0, 0, 0, // mov r10d,8
            0x0F, 0x05, // syscall
            0x31, 0xC9, // xor ecx,ecx
            0x48, 0xB8, // mov rax,entry
        ];
        let next = 22;
        let mask = (THREAD_MASK as u32 - next).to_le_bytes();
        code[18..22].copy_from_slice(&mask);
        code.extend(entry.to_le_bytes());
        code.extend([
            0xFF, 0xD0, // call rax
            0xB8, 0x3C, 0, 0, 0, // mov eax,exit
            0x31, 0xFF, // xor edi,edi
            0x0F, 0x05, // syscall
        ]);
        code.resize(THREAD_MASK as usize, 0xCC);
        code.extend(u64::MAX.to_le_bytes());
        code
    }

    pub(super) fn remote_start_thread(
        pid: u32,
        block: u64,
        size: usize,
        entry: u64,
    ) -> Result<u64, PtraceError> {
        validate_target_pid(pid)?;
        let page = sys::page_size()?;
        let size = validate_page_aligned_range(block, size, page)?;
        if size < MIN_THREAD_BLOCK as u64 {
            return Err(PtraceError::InvalidArgument(
                "thread block is too small".into(),
            ));
        }
        let stop = StopAllGuard::acquire(pid)?;
        let thread = stop.select_x64_thread()?;
        let tls = block + THREAD_TLS;
        let running = block + THREAD_RUNNING;
        for (at, word) in (block..).step_by(8).zip(thread_code(entry).chunks(8)) {
            let word = word.try_into().expect("whole words");
            ptrace_pokedata(thread.tid, at, u64::from_le_bytes(word))?;
        }
        // The thread header points at itself. The kernel replaces `running`
        // with the thread's id, and clears it when the thread has gone.
        for (at, word) in [(tls, tls), (tls + 0x10, tls), (running, 1)] {
            ptrace_pokedata(thread.tid, at, word)?;
        }

        let mut sud = SudGuard::disable_if_active(thread)?;
        let saved_regs = ptrace_getregs(thread.tid)?;
        let mut guard = SyscallGuard {
            stop: &stop,
            thread,
            saved_regs,
            inject_addr: block,
            trap: block + 8,
            original_word: 0,
            code_patched: false,
            regs_modified: false,
        };
        let flags = libc::CLONE_VM
            | libc::CLONE_FS
            | libc::CLONE_FILES
            | libc::CLONE_SIGHAND
            | libc::CLONE_THREAD
            | libc::CLONE_SYSVSEM
            | libc::CLONE_SETTLS
            | libc::CLONE_PARENT_SETTID
            | libc::CLONE_CHILD_SETTID
            | libc::CLONE_CHILD_CLEARTID;
        let mut regs = saved_regs;
        regs.rip = block;
        regs.orig_rax = u64::MAX;
        regs.rax = libc::SYS_clone as u64;
        regs.rdi = flags as u64;
        regs.rsi = block + size;
        regs.rdx = block + THREAD_STARTED;
        regs.r10 = running;
        regs.r8 = tls;
        ptrace_setregs(thread.tid, &regs)?;
        guard.regs_modified = true;
        let result = guard.run_to_trap();
        guard.restore()?;
        sud.restore()?;
        // A signal can stop the parent after the system call but before `int3`.
        let started = ptrace_peekdata(thread.tid, block + THREAD_STARTED)? as u32;
        if result.is_err() && started != 0 {
            return Ok(running);
        }
        match result? {
            error @ -4095..0 => Err(PtraceError::from_errno(-error as i32)),
            _ => Ok(running),
        }
    }

    pub(super) fn guarded_code_patch(
        pid: u32,
        patches: &[CodePatch],
        guarded_ranges: &[(u64, u64)],
    ) -> Result<(), PtraceError> {
        validate_target_pid(pid)?;
        if patches.is_empty() {
            return Err(PtraceError::InvalidArgument(
                "patches must not be empty".into(),
            ));
        }

        let mut all_guarded: Vec<(u64, u64)> =
            Vec::with_capacity(patches.len() + guarded_ranges.len());
        let mut patch_spans: Vec<(u64, u64)> = Vec::with_capacity(patches.len());
        let mut total_bytes: usize = 0;

        for patch in patches {
            if patch.address == 0 {
                return Err(PtraceError::InvalidArgument(
                    "patch address must be non-zero".into(),
                ));
            }
            if patch.bytes.is_empty() {
                return Err(PtraceError::InvalidArgument(
                    "patch bytes must not be empty".into(),
                ));
            }
            if let Some(exp) = &patch.expected
                && exp.len() != patch.bytes.len()
            {
                return Err(PtraceError::InvalidArgument(format!(
                    "expected length ({}) does not match replacement length ({})",
                    exp.len(),
                    patch.bytes.len()
                )));
            }
            let end = patch
                .address
                .checked_add(patch.bytes.len() as u64)
                .ok_or_else(|| PtraceError::InvalidArgument("patch range overflows u64".into()))?;
            // Ensure aligned word end also does not overflow.
            let _word_end = end.checked_add(7).ok_or_else(|| {
                PtraceError::InvalidArgument("patch word end overflows u64".into())
            })?;
            total_bytes = total_bytes.saturating_add(patch.bytes.len());
            patch_spans.push((patch.address, end));
            all_guarded.push((patch.address, end));
        }

        // Reject overlapping patches so pre-image checks are unambiguous.
        patch_spans.sort_unstable();
        for pair in patch_spans.windows(2) {
            if pair[1].0 < pair[0].1 {
                return Err(PtraceError::InvalidArgument(format!(
                    "overlapping patches: {:#x}..{:#x} and {:#x}..{:#x}",
                    pair[0].0, pair[0].1, pair[1].0, pair[1].1
                )));
            }
        }

        for &(start, end) in guarded_ranges {
            if start > end {
                return Err(PtraceError::InvalidArgument(format!(
                    "invalid guarded range: start {start:#x} > end {end:#x}"
                )));
            }
            if start < end {
                all_guarded.push((start, end));
            }
        }

        let stop = StopAllGuard::acquire(pid)?;
        stop.ensure_no_rip_in_ranges(&all_guarded)?;

        // Stage all 8-byte aligned words into a map `(orig_bytes, new_bytes)`.
        let mut words: BTreeMap<u64, ([u8; 8], [u8; 8])> = BTreeMap::new();

        for patch in patches {
            let start = patch.address;
            let end = start + patch.bytes.len() as u64;
            let word_start = start & !7;
            let word_end = (end + 7) & !7;

            let mut w = word_start;
            while w < word_end {
                if let std::collections::btree_map::Entry::Vacant(entry) = words.entry(w) {
                    let raw = ptrace_peekdata(stop.leader, w)?;
                    let bytes = raw.to_ne_bytes();
                    entry.insert((bytes, bytes));
                }
                w += 8;
            }

            // Verify optional expected bytes against the original snapshot.
            if let Some(expected) = &patch.expected {
                for (i, &exp_byte) in expected.iter().enumerate() {
                    let addr = start + i as u64;
                    let w_addr = addr & !7;
                    let off = (addr & 7) as usize;
                    let orig_byte = words[&w_addr].0[off];
                    if orig_byte != exp_byte {
                        return Err(PtraceError::StaleBytes);
                    }
                }
            }

            // Apply replacement bytes to staged `new_bytes`.
            for (i, &new_byte) in patch.bytes.iter().enumerate() {
                let addr = start + i as u64;
                let w_addr = addr & !7;
                let off = (addr & 7) as usize;
                words.get_mut(&w_addr).expect("word staged").1[off] = new_byte;
            }
        }

        // Write all staged words; roll back every written word on any error.
        let mut written_words: Vec<(u64, [u8; 8])> = Vec::with_capacity(words.len());
        for (word_addr, (orig_bytes, new_bytes)) in words {
            let new_word = u64::from_ne_bytes(new_bytes);
            if let Err(err) = ptrace_pokedata(stop.leader, word_addr, new_word) {
                let mut rollback_err: Option<PtraceError> = None;
                for &(prev_addr, prev_orig) in written_words.iter().rev() {
                    if let Err(re) =
                        ptrace_pokedata(stop.leader, prev_addr, u64::from_ne_bytes(prev_orig))
                        && rollback_err.is_none()
                    {
                        rollback_err = Some(re);
                    }
                }
                let reason = match rollback_err {
                    Some(re) => format!("{err}; rollback also failed: {re}"),
                    None => format!("{err} (rolled back)"),
                };
                return Err(PtraceError::PartialWrite {
                    address: word_addr,
                    written: (written_words.len() * 8).min(total_bytes),
                    total: total_bytes,
                    reason,
                });
            }
            written_words.push((word_addr, orig_bytes));
        }

        Ok(())
    }
}

/// Allocates anonymous memory of `size` bytes (`1..=16 MiB`, rounded up to page
/// size) in target process `pid` with permissions `prot`.
///
/// If `near` is `Some(target)` and the kernel's initial `mmap` lands outside
/// `±(i32::MAX - size)` of `target`, the out-of-range mapping is immediately
/// unmapped and `/proc/<pid>/maps` gaps within `[target - 0x7FFF_0000, target + 0x7FFF_0000]`
/// are tried with `MAP_FIXED_NOREPLACE` (up to 8 closest gaps, retrying on `EEXIST`).
pub fn remote_mmap(
    pid: u32,
    size: usize,
    near: Option<u64>,
    prot: MemProt,
) -> Result<u64, PtraceError> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        imp::remote_mmap(pid, size, near, prot)
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        let _ = (pid, size, near, prot);
        Err(PtraceError::Unsupported(
            "remote_mmap is only supported on Linux x86_64".into(),
        ))
    }
}

/// Allocates anonymous memory for a target running 32-bit code, whether a real
/// 32-bit process or a 32-bit Windows program under Wine's WoW64.
///
/// The result is always below 4 GiB, where `rel32` jumps reach every address.
/// Under Wine it may come from unused reserved address space above 2 GiB, to
/// which [`remote_munmap`] returns it.
pub fn remote_mmap32(pid: u32, size: usize, prot: MemProt) -> Result<u64, PtraceError> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        imp::remote_mmap32(pid, size, prot)
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        let _ = (pid, size, prot);
        Err(PtraceError::Unsupported(
            "remote_mmap32 is only supported on Linux x86_64".into(),
        ))
    }
}

/// Unmaps `[address, address + aligned_size)` in target process `pid`.
///
/// Validates page alignment of `address` and `1..=16 MiB` bounds on `size`.
/// Rejects with [`PtraceError::Busy`] without unmapping if ANY stopped thread's
/// `RIP` lies inside `[address, address + aligned_size)`.
pub fn remote_munmap(pid: u32, address: u64, size: usize) -> Result<(), PtraceError> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        imp::remote_munmap(pid, address, size)
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        let _ = (pid, address, size);
        Err(PtraceError::Unsupported(
            "remote_munmap is only supported on Linux x86_64".into(),
        ))
    }
}

/// Changes memory protection of `[address, address + aligned_size)` in `pid`.
///
/// Validates page alignment of `address` and `1..=16 MiB` bounds on `size`.
/// When removing execute permission (`!prot.exec`), rejects with
/// [`PtraceError::Busy`] if ANY stopped thread's `RIP` lies inside
/// `[address, address + aligned_size)`.
pub fn remote_mprotect(
    pid: u32,
    address: u64,
    size: usize,
    prot: MemProt,
) -> Result<(), PtraceError> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        imp::remote_mprotect(pid, address, size, prot)
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        let _ = (pid, address, size, prot);
        Err(PtraceError::Unsupported(
            "remote_mprotect is only supported on Linux x86_64".into(),
        ))
    }
}

/// Applies one or more code patches while all target threads are stopped.
///
/// - Rejects with [`PtraceError::Busy`] if ANY stopped thread's `RIP` lies
///   inside any patch span or any half-open `(start, end)` range in `guarded_ranges`.
/// - Verifies optional `expected` bytes before mutating any memory, returning
///   [`PtraceError::StaleBytes`] on mismatch.
/// - Writes word-aligned via `PTRACE_PEEKDATA`/`PTRACE_POKEDATA` (no syscall
///   injection, so Wine/Proton processes are permitted) and rolls back all
///   written words if a partial write error occurs.
pub fn guarded_code_patch(
    pid: u32,
    patches: &[CodePatch],
    guarded_ranges: &[(u64, u64)],
) -> Result<(), PtraceError> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        imp::guarded_code_patch(pid, patches, guarded_ranges)
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        let _ = (pid, patches, guarded_ranges);
        Err(PtraceError::Unsupported(
            "guarded_code_patch is only supported on Linux x86_64".into(),
        ))
    }
}

/// Offset in the block of [`remote_start_thread`] of a 32-bit word that is not
/// zero once the thread exists.
pub const THREAD_STARTED: u64 = 0xF8;
/// Offset of the 32-bit word that becomes zero when the thread has ended: `tid`
/// in glibc's x86-64 `struct pthread`, which some of its locks compare.
pub const THREAD_RUNNING: u64 = 0x8000 + 0x2D0;

/// Run the 64-bit code at `entry` on a new thread of a native Linux process.
///
/// `block` is zeroed, page-aligned, readable, writable and executable memory
/// of at least 64 KiB in the target. It holds the thread's stack and storage,
/// and must stay mapped until the 32-bit word at the returned address is zero.
/// After an error the thread may still exist: free the block only if the word
/// at [`THREAD_STARTED`] is zero.
pub fn remote_start_thread(
    pid: u32,
    block: u64,
    size: usize,
    entry: u64,
) -> Result<u64, PtraceError> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        imp::remote_start_thread(pid, block, size, entry)
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        let _ = (pid, block, size, entry);
        Err(PtraceError::Unsupported(
            "remote threads require Linux x86-64".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wine_exe_detection_matches_loaders() {
        assert!(is_wine_exe_name("wine"));
        assert!(is_wine_exe_name("wine64"));
        assert!(is_wine_exe_name("wine-preloader"));
        assert!(is_wine_exe_name("wine64-preloader"));
        assert!(is_wine_exe_name("/usr/bin/wine64"));
        assert!(is_wine_exe_name(
            "/opt/proton/files/bin/wine64-preloader (deleted)"
        ));
        assert!(is_wine_exe_name("/usr/bin/wine (deleted)"));

        assert!(!is_wine_exe_name("/usr/bin/wineserver"));
        assert!(!is_wine_exe_name("/usr/bin/winecfg"));
        assert!(!is_wine_exe_name("/home/user/wine/game"));
        assert!(!is_wine_exe_name("/usr/bin/cheat-star"));
        assert!(!is_wine_exe_name(""));
    }

    #[test]
    fn gap_finder_picks_closest_within_rel32_window() {
        let target = 0x0000_5555_5560_0000u64;
        // Map a block right over target, leaving a small gap below and a close gap above.
        let maps = "\
555555500000-555555510000 r-xp 00000000 00:00 0 /bin/app
5555555f0000-555555610000 r-xp 00000000 00:00 0 /bin/app
555555620000-555555700000 rw-p 00000000 00:00 0 [heap]
";
        let gaps = find_nearby_map_gaps(maps, target, 0x1000, 0x1000, 8);
        assert!(!gaps.is_empty());
        // Gap [555555510000, 5555555f0000) closest choice is 5555555ef000 (dist 0x11000).
        // Gap [555555610000, 555555620000) closest choice is 555555610000 (dist 0x10000).
        assert_eq!(gaps[0], 0x0000_5555_5561_0000);
        assert_eq!(gaps[1], 0x0000_5555_555e_f000);
        for &g in &gaps {
            assert_eq!(g % 0x1000, 0);
            assert!(is_within_rel32_range(g, 0x1000, target));
        }
    }

    #[test]
    fn gap_finder_skips_gaps_too_small_and_respects_boundaries() {
        let target = 0x0000_0000_0002_0000u64;
        // Near low user address boundary (min 0x10000).
        let maps = "\
00010000-0001f000 r-xp 00000000 00:00 0 /bin/low
00020000-00030000 r-xp 00000000 00:00 0 /bin/target
00031000-80020000 rw-p 00000000 00:00 0 /bin/huge
";
        // Request 0x2000: both [0x1f000, 0x20000) and [0x30000, 0x31000) are only 0x1000!
        let gaps = find_nearby_map_gaps(maps, target, 0x2000, 0x1000, 8);
        assert!(gaps.is_empty());

        // Request 0x1000: both 0x1000 gaps fit, closest to 0x20000 is 0x1f000 (dist 0x1000).
        let gaps = find_nearby_map_gaps(maps, target, 0x1000, 0x1000, 8);
        assert_eq!(gaps, vec![0x0001_f000, 0x0003_0000]);
    }

    #[test]
    fn gap_finder_handles_high_address_cap_and_empty_maps() {
        // Near 47-bit user VA ceiling.
        let target = 0x0000_7FFF_FFFE_0000u64;
        let maps = "7ffffffe0000-7fffffff0000 r-xp 00000000 00:00 0 [vdso]\n";
        let gaps = find_nearby_map_gaps(maps, target, 0x2000, 0x1000, 8);
        assert_eq!(gaps, vec![0x0000_7FFF_FFFD_E000]);

        // Empty maps gives the page-aligned target itself.
        let empty_gaps = find_nearby_map_gaps("", 0x0000_4000_0000_1234, 0x1000, 0x1000, 8);
        assert_eq!(empty_gaps, vec![0x0000_4000_0000_1000]);
    }

    #[test]
    fn gap_finder_caps_candidate_count_and_rejects_invalid_inputs() {
        let target = 0x0000_4000_0000_0000u64;
        let mut maps = String::new();
        for i in 0..20u64 {
            let start = target + i * 0x4000;
            let end = start + 0x2000;
            maps.push_str(&format!("{start:x}-{end:x} rw-p 00000000 00:00 0\n"));
        }
        let gaps = find_nearby_map_gaps(&maps, target, 0x1000, 0x1000, 8);
        assert_eq!(gaps.len(), 8);
        assert!(find_nearby_map_gaps(&maps, target, 0, 0x1000, 8).is_empty());
        assert!(find_nearby_map_gaps(&maps, target, 0x1000, 0, 8).is_empty());
        assert!(find_nearby_map_gaps(&maps, target, 0x1000, 3000, 8).is_empty());
        assert!(find_nearby_map_gaps(&maps, target, 0x1000, 0x1000, 0).is_empty());
    }

    #[test]
    fn gap_finder_bounded_respects_wow64_ceiling_and_prot_none_reservations() {
        const WOW64_MAX: u64 = 0x7FFE_0000;
        let target = 0x0040_1000u64;

        // Wine32 WoW64 pre-reserves the entire < 2 GiB range with `---p` (`PROT_NONE`)
        // around loaded 32-bit PE images: bounded search MUST return empty rather than
        // crossing `0x7FFE_0000` or overwriting `---p` reservations.
        let fully_reserved_maps = "\
00010000-00400000 ---p 00000000 00:00 0
00400000-00405000 r-xp 00000000 00:00 0 /tmp/cs-score32.exe
00405000-7ffe0000 ---p 00000000 00:00 0
7ffe0000-7ffe1000 r--p 00000000 00:00 0
";
        let none =
            find_nearby_map_gaps_bounded(fully_reserved_maps, target, 0x1000, 0x1000, WOW64_MAX, 8);
        assert!(
            none.is_empty(),
            "expected no gaps when < 0x7FFE_0000 is fully reserved with ---p, got {none:#x?}"
        );
        // Unbounded search WOULD find a gap above 0x7FFE_1000, proving the bound matters.
        let unbounded = find_nearby_map_gaps(fully_reserved_maps, target, 0x1000, 0x1000, 8);
        assert!(
            unbounded.iter().all(|&a| a >= WOW64_MAX),
            "unbounded gaps should only lie above 0x7FFE_0000: {unbounded:#x?}"
        );

        // When a genuine unmapped gap exists below 0x7FFE_0000, bounded search returns it
        // while still respecting `---p` regions and refusing anything >= 0x7FFE_0000.
        let partial_maps = "\
00010000-00400000 ---p 00000000 00:00 0
00400000-00405000 r-xp 00000000 00:00 0 /tmp/cs-score32.exe
00410000-7ffe0000 ---p 00000000 00:00 0
";
        let partial =
            find_nearby_map_gaps_bounded(partial_maps, target, 0x2000, 0x1000, WOW64_MAX, 8);
        assert_eq!(partial, vec![0x0040_5000]);
        assert!(partial[0] + 0x2000 <= WOW64_MAX);
    }

    #[test]
    fn reserved_space_above_2_gib_is_found_only_when_anonymous_and_inaccessible() {
        let maps = "\
00400000-00401000 r--p 00000000 00:2b 7 /tmp/game.exe
00c6f000-7aae0000 ---p 00000000 00:00 0
80000000-100000000 ---p 00000000 00:00 0
";
        assert_eq!(find_reserved_32(maps, 0x2000, 0x1000), Some(HIGH_32));
        // A cave splits the reservation. The next one goes beside it.
        let split = "\
80000000-e0000000 ---p 00000000 00:00 0
e0000000-e0001000 rwxp 00000000 00:00 0
e0001000-100000000 ---p 00000000 00:00 0
";
        assert_eq!(find_reserved_32(split, 0x1000, 0x1000), Some(0xDFFF_F000));
        let used = "\
80000000-90000000 rw-p 00000000 00:00 0
90000000-a0000000 ---p 00000000 00:2b 9 /tmp/guard
a0000000-a0001000 ---p 00000000 00:00 0
7fff00000000-7ffff0000000 ---p 00000000 00:00 0
";
        assert_eq!(find_reserved_32(used, 0x2000, 0x1000), None);
        assert_eq!(find_reserved_32(used, 0x1000, 0x1000), Some(0xA000_0000));
    }
}
