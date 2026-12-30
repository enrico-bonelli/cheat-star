//! Safe remote memory management (`mmap`/`munmap`/`mprotect`) and RIP-guarded
//! code patching wired to `cheat-star-ptrace`.
//!
//! All `unsafe` FFI stays isolated inside `crates/cheat-star-ptrace`; this
//! module enforces `Session`'s `AccessMode::ReadWrite` and
//! `WritePolicy::CodePatch` opt-in policy gates, validates process identity
//! before and after ptrace operations, and tracks session-owned allocations.

use super::{AccessError, AccessMode, Session, WritePolicy};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

/// Maximum remote allocation / protection / unmap size allowed per call (16 MiB).
pub const MAX_REMOTE_SIZE: usize = 16 * 1024 * 1024;
/// Maximum number of concurrent session-tracked remote allocations.
pub const MAX_REMOTE_ALLOCATIONS: usize = 256;
/// Maximum cumulative page-aligned bytes across active session-tracked allocations (64 MiB).
pub const MAX_TOTAL_REMOTE_BYTES: usize = 64 * 1024 * 1024;

/// Atomic session remote allocation tracker covering both active mappings and
/// in-flight `remote_mmap` reservations so concurrent callers cannot exceed caps.
#[derive(Default)]
pub(crate) struct RemoteAllocBudget {
    pub(crate) active: BTreeMap<u64, usize>,
    pub(crate) reserved_count: usize,
    pub(crate) reserved_bytes: usize,
    /// Memory that Windows allocated for a 32-bit game, by address: its size,
    /// and whether it waits for the next allocation. It stays with the game.
    regions: BTreeMap<u64, (usize, bool)>,
}

#[cfg(target_os = "linux")]
impl RemoteAllocBudget {
    /// The smallest unused region with room for `size` bytes.
    pub(super) fn take_region(&mut self, size: usize) -> Option<u64> {
        let fitting = self.regions.iter_mut();
        let (&address, slot) = fitting
            .filter(|(_, (capacity, unused))| *unused && *capacity >= size)
            .min_by_key(|(_, (capacity, _))| *capacity)?;
        slot.1 = false;
        Some(address)
    }

    pub(super) fn add_region(&mut self, address: u64, capacity: usize) {
        self.regions.insert(address, (capacity, false));
    }

    /// Whether `address` is a region worth keeping. Forgets it if too much
    /// memory already waits: Windows then never uses the address again.
    pub(super) fn keeps_region(&mut self, address: u64) -> bool {
        let Some(&(capacity, _)) = self.regions.get(&address) else {
            return false;
        };
        let waiting = self.regions.values().filter(|(_, unused)| *unused);
        let waiting: usize = waiting.map(|(capacity, _)| capacity).sum();
        if waiting + capacity > MAX_TOTAL_REMOTE_BYTES {
            self.regions.remove(&address);
            return false;
        }
        true
    }

    fn release_region(&mut self, address: u64) {
        if let Some(slot) = self.regions.get_mut(&address) {
            slot.1 = true;
        }
    }
}

/// Who may free a named cave. Scripts reuse names such as `newmem`, so a name
/// alone never identifies an allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CaveOwner {
    /// Created by `globalalloc` and visible to every script.
    Shared,
    /// A table record, whose `[ENABLE]` and `[DISABLE]` share one key.
    Record(usize),
    /// A script run without a record, identified by a hash of its text.
    Script(u64),
}

impl CaveOwner {
    pub(crate) fn script(text: &str) -> Self {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        Self::Script(hasher.finish())
    }
}

/// Live named caves, plus the names each owner already freed.
#[derive(Default)]
pub(crate) struct NamedAllocations {
    active: BTreeMap<(CaveOwner, String), RemoteAllocation>,
    freed: BTreeSet<(CaveOwner, String)>,
    /// Bytes replaced by each script that is still enabled, by address.
    hooks: BTreeMap<(CaveOwner, u64), Vec<u8>>,
}

impl NamedAllocations {
    /// A shared cave, or the only private one with this name.
    fn unambiguous(&self, name: &str) -> Option<RemoteAllocation> {
        if let Some(found) = self.active.get(&(CaveOwner::Shared, name.to_owned())) {
            return Some(*found);
        }
        let mut found = self.active.iter().filter(|((_, key), _)| key == name);
        match (found.next(), found.next()) {
            (Some((_, &only)), None) => Some(only),
            _ => None,
        }
    }

    fn owned(&self, owner: CaveOwner, name: &str) -> Option<RemoteAllocation> {
        let key = (owner, name.to_owned());
        if let Some(found) = self.active.get(&key) {
            return Some(*found);
        }
        if self.freed.contains(&key) {
            return None;
        }
        match owner {
            // Table records share only `globalalloc` caves, never another
            // record's private `alloc(...)` cave.
            CaveOwner::Record(_) => self
                .active
                .get(&(CaveOwner::Shared, name.to_owned()))
                .copied(),
            CaveOwner::Shared => None,
            // Loose scripts may enable and disable with different texts.
            CaveOwner::Script(_) => self.unambiguous(name),
        }
    }
}

struct AllocationReservation<'a> {
    budget: &'a Mutex<RemoteAllocBudget>,
    reserved_bytes: usize,
    committed: bool,
}

impl<'a> AllocationReservation<'a> {
    fn acquire(budget: &'a Mutex<RemoteAllocBudget>, size: usize) -> Result<Self> {
        let needed = size.next_multiple_of(4096);
        let mut guard = budget.lock().unwrap_or_else(|p| p.into_inner());
        ensure!(
            guard.active.len().saturating_add(guard.reserved_count) < MAX_REMOTE_ALLOCATIONS,
            "Active remote allocation count limit exceeded (max {MAX_REMOTE_ALLOCATIONS})"
        );
        let current_bytes: usize = guard.active.values().copied().fold(0usize, |acc, s| {
            acc.saturating_add(s.next_multiple_of(4096))
        });
        ensure!(
            current_bytes
                .saturating_add(guard.reserved_bytes)
                .saturating_add(needed)
                <= MAX_TOTAL_REMOTE_BYTES,
            "Active remote allocation byte limit exceeded (max {MAX_TOTAL_REMOTE_BYTES} bytes)"
        );
        guard.reserved_count = guard.reserved_count.saturating_add(1);
        guard.reserved_bytes = guard.reserved_bytes.saturating_add(needed);
        Ok(Self {
            budget,
            reserved_bytes: needed,
            committed: false,
        })
    }

    fn commit(mut self, address: u64, size: usize) {
        let mut guard = self.budget.lock().unwrap_or_else(|p| p.into_inner());
        guard.reserved_count = guard.reserved_count.saturating_sub(1);
        guard.reserved_bytes = guard.reserved_bytes.saturating_sub(self.reserved_bytes);
        guard.active.insert(address, size);
        self.committed = true;
    }
}

impl Drop for AllocationReservation<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let mut guard = self.budget.lock().unwrap_or_else(|p| p.into_inner());
            guard.reserved_count = guard.reserved_count.saturating_sub(1);
            guard.reserved_bytes = guard.reserved_bytes.saturating_sub(self.reserved_bytes);
        }
    }
}

/// Memory protection presets for remote allocations and protection changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteProt {
    ReadWrite,
    ReadExec,
    ReadWriteExec,
}

#[cfg(target_os = "linux")]
impl RemoteProt {
    fn to_ptrace(self) -> cheat_star_ptrace::MemProt {
        match self {
            Self::ReadWrite => cheat_star_ptrace::MemProt::RW,
            Self::ReadExec => cheat_star_ptrace::MemProt::RX,
            Self::ReadWriteExec => cheat_star_ptrace::MemProt::RWX,
        }
    }
}

/// Record of an allocation created in the remote target process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteAllocation {
    pub address: u64,
    pub size: usize,
}

/// A single contiguous code patch applied atomically under Stop-All + RIP guard.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuardedPatch {
    pub address: u64,
    pub expected: Option<Vec<u8>>,
    pub bytes: Vec<u8>,
}

#[cfg(target_os = "linux")]
pub(super) fn map_ptrace_error(err: cheat_star_ptrace::PtraceError) -> anyhow::Error {
    use cheat_star_ptrace::PtraceError;
    match err {
        PtraceError::PermissionDenied => anyhow::Error::new(AccessError::Denied),
        PtraceError::ProcessExited => anyhow::Error::new(AccessError::Closed),
        PtraceError::ProcessReplaced => anyhow::Error::new(AccessError::Replaced),
        PtraceError::Busy(msg) if msg.ends_with("Debugger") => AccessError::Busy(
            "The debugger is open. Close it, or stop the AI agent that uses it".into(),
        )
        .into(),
        PtraceError::Busy(msg) => anyhow::Error::new(AccessError::Busy(msg)),
        PtraceError::Unsupported(msg) => anyhow::Error::new(AccessError::Unsupported(msg)),
        PtraceError::Timeout => anyhow::Error::new(AccessError::Timeout),
        PtraceError::StaleBytes => anyhow::Error::new(AccessError::StaleBytes),
        PtraceError::InvalidArgument(msg) => anyhow::anyhow!(msg),
        PtraceError::PartialWrite {
            address,
            written,
            total,
            reason,
        } => anyhow::anyhow!("{reason}").context(AccessError::PartialWrite {
            address,
            written,
            total,
        }),
        PtraceError::Io(io_err) => super::access::classify(io_err.into()),
    }
}

impl Session {
    pub(super) fn require_code_patch(&self, policy: WritePolicy) -> Result<()> {
        ensure!(self.mode == AccessMode::ReadWrite, AccessError::ReadOnly);
        ensure!(
            policy == WritePolicy::CodePatch,
            "Remote memory and code-cave patching require WritePolicy::CodePatch opt-in"
        );
        Ok(())
    }

    pub(super) fn lock_budget(&self) -> std::sync::MutexGuard<'_, RemoteAllocBudget> {
        self.remote_allocations
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn invalidate_watch_maps(&self) {
        if let Ok(mut guard) = self.watch_maps.lock() {
            *guard = None;
        }
        self.invalidate_read_maps();
    }

    /// Allocate `size` bytes of `RWX` memory in the attached process (optionally
    /// within ±2 GiB of `near` for `rel32` code caves).
    ///
    /// Requires `AccessMode::ReadWrite` and `WritePolicy::CodePatch`.
    pub fn allocate_memory(&self, size: usize, near: Option<u64>) -> Result<u64> {
        self.allocate_memory_with_prot(size, near, RemoteProt::ReadWriteExec)
    }

    /// Allocate `size` bytes with explicit [`RemoteProt`] permissions in the
    /// attached process.
    ///
    /// Requires `AccessMode::ReadWrite` and `WritePolicy::CodePatch`.
    pub fn allocate_memory_with_prot(
        &self,
        size: usize,
        near: Option<u64>,
        prot: RemoteProt,
    ) -> Result<u64> {
        self.allocate_memory_with_policy(size, near, prot, self.write_policy)
    }

    /// Allocate `size` bytes with explicit [`RemoteProt`] and policy override
    /// (still requires `self.mode == AccessMode::ReadWrite` and
    /// `policy == WritePolicy::CodePatch`).
    pub fn allocate_memory_with_policy(
        &self,
        size: usize,
        near: Option<u64>,
        prot: RemoteProt,
        policy: WritePolicy,
    ) -> Result<u64> {
        self.require_code_patch(policy)?;
        ensure!(
            (1..=MAX_REMOTE_SIZE).contains(&size),
            "Remote allocation size must be 1–{MAX_REMOTE_SIZE} bytes"
        );
        let reservation = AllocationReservation::acquire(&self.remote_allocations, size)?;
        self.process.check()?;

        #[cfg(target_os = "linux")]
        let address = if matches!(self.pointer_width(), Ok(4)) {
            let address = self.allocate_32(size, policy)?;
            if prot != RemoteProt::ReadWriteExec {
                cheat_star_ptrace::remote_mprotect(
                    self.process.pid,
                    address,
                    size,
                    prot.to_ptrace(),
                )
                .map_err(map_ptrace_error)?;
            }
            address
        } else {
            cheat_star_ptrace::remote_mmap(self.process.pid, size, near, prot.to_ptrace())
                .map_err(map_ptrace_error)?
        };
        #[cfg(not(target_os = "linux"))]
        let address: u64 = {
            let _ = (near, prot);
            return Err(AccessError::Unsupported(
                "Remote memory allocation is only supported on Linux".into(),
            )
            .into());
        };

        self.invalidate_watch_maps();
        reservation.commit(address, size);
        self.process.check()?;
        Ok(address)
    }

    /// Unmap a remote allocation in the attached process. When `size` is `None`,
    /// looks up the size recorded by [`Self::allocate_memory`].
    ///
    /// Refuses with [`AccessError::Busy`] if any stopped thread's `RIP` lies
    /// inside the target region.
    pub fn free_memory(&self, address: u64, size: Option<usize>) -> Result<()> {
        self.free_memory_with_policy(address, size, self.write_policy)
    }

    /// Unmap a remote allocation with an explicit policy override.
    pub fn free_memory_with_policy(
        &self,
        address: u64,
        size: Option<usize>,
        policy: WritePolicy,
    ) -> Result<()> {
        self.require_code_patch(policy)?;
        ensure!(address != 0, "Remote deallocation address must be non-zero");
        let resolved_size = match size {
            Some(s) => {
                ensure!(
                    (1..=MAX_REMOTE_SIZE).contains(&s),
                    "Remote deallocation size must be 1–{MAX_REMOTE_SIZE} bytes"
                );
                s
            }
            None => self
                .remote_allocations
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .active
                .get(&address)
                .copied()
                .with_context(|| {
                    format!(
                        "Unknown remote allocation at {address:X}; pass an explicit size to free it"
                    )
                })?,
        };
        self.process.check()?;
        self.wait_for_threads(address, address.saturating_add(resolved_size as u64))?;

        #[cfg(target_os = "linux")]
        let recycled = self.recycle_region(address, resolved_size, policy)?;
        #[cfg(target_os = "linux")]
        if !recycled {
            cheat_star_ptrace::remote_munmap(self.process.pid, address, resolved_size)
                .map_err(map_ptrace_error)?;
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = resolved_size;
            return Err(AccessError::Unsupported(
                "Remote memory deallocation is only supported on Linux".into(),
            )
            .into());
        }

        self.invalidate_watch_maps();
        {
            let mut budget = self.lock_budget();
            budget.active.remove(&address);
            #[cfg(target_os = "linux")]
            budget.release_region(address);
        }
        let mut named = self.lock_named();
        let pruned: Vec<_> = named
            .active
            .iter()
            .filter(|&(_, alloc)| alloc.address == address)
            .map(|(key, _)| key.clone())
            .collect();
        for key in pruned {
            named.active.remove(&key);
            named.freed.insert(key);
        }
        drop(named);
        self.process.check()?;
        Ok(())
    }

    /// Change memory protection on `[address, address + size)` in the attached
    /// process.
    ///
    /// Requires `AccessMode::ReadWrite` and `WritePolicy::CodePatch`.
    pub fn protect_memory(&self, address: u64, size: usize, prot: RemoteProt) -> Result<()> {
        self.protect_memory_with_policy(address, size, prot, self.write_policy)
    }

    /// Change memory protection with an explicit policy override.
    pub fn protect_memory_with_policy(
        &self,
        address: u64,
        size: usize,
        prot: RemoteProt,
        policy: WritePolicy,
    ) -> Result<()> {
        self.require_code_patch(policy)?;
        ensure!(address != 0, "Remote mprotect address must be non-zero");
        ensure!(
            (1..=MAX_REMOTE_SIZE).contains(&size),
            "Remote mprotect size must be 1–{MAX_REMOTE_SIZE} bytes"
        );
        self.process.check()?;

        #[cfg(target_os = "linux")]
        cheat_star_ptrace::remote_mprotect(self.process.pid, address, size, prot.to_ptrace())
            .map_err(map_ptrace_error)?;
        #[cfg(not(target_os = "linux"))]
        {
            let _ = prot;
            return Err(AccessError::Unsupported(
                "Remote memory protection change is only supported on Linux".into(),
            )
            .into());
        }

        self.invalidate_watch_maps();
        self.process.check()?;
        Ok(())
    }

    /// Suspend execution of the attached process via `SIGSTOP`.
    ///
    /// Requires `AccessMode::ReadWrite`.
    pub fn pause(&self) -> Result<()> {
        ensure!(self.mode == AccessMode::ReadWrite, AccessError::ReadOnly);
        self.process.check()?;
        #[cfg(target_os = "linux")]
        {
            let raw = i32::try_from(self.process.pid).context("Process ID out of range")?;
            let pid = rustix::process::Pid::from_raw(raw).context("Invalid process ID")?;
            rustix::process::kill_process(pid, rustix::process::Signal::STOP)
                .map_err(|err| super::access::classify(std::io::Error::from(err).into()))?;
            self.process.check()?;
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(
                AccessError::Unsupported("Process pause/unpause is only supported on Linux".into())
                    .into(),
            )
        }
    }

    /// Resume execution of the attached process via `SIGCONT`.
    ///
    /// Requires `AccessMode::ReadWrite`.
    pub fn unpause(&self) -> Result<()> {
        ensure!(self.mode == AccessMode::ReadWrite, AccessError::ReadOnly);
        self.process.check()?;
        #[cfg(target_os = "linux")]
        {
            let raw = i32::try_from(self.process.pid).context("Process ID out of range")?;
            let pid = rustix::process::Pid::from_raw(raw).context("Invalid process ID")?;
            rustix::process::kill_process(pid, rustix::process::Signal::CONT)
                .map_err(|err| super::access::classify(std::io::Error::from(err).into()))?;
            self.process.check()?;
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(
                AccessError::Unsupported("Process pause/unpause is only supported on Linux".into())
                    .into(),
            )
        }
    }

    /// Atomically apply one or more code patches under Stop-All + RIP guard.
    ///
    /// Every patch span must lie inside a private mapping allowed by
    /// [`WritePolicy::CodePatch`], and no thread's `RIP` may fall inside any
    /// patch span or `guarded_ranges`.
    pub fn guarded_code_patch(
        &self,
        patches: &[GuardedPatch],
        guarded_ranges: &[(u64, u64)],
    ) -> Result<()> {
        self.guarded_code_patch_with_policy(patches, guarded_ranges, self.write_policy)
    }

    /// Atomically apply code patches under Stop-All + RIP guard with an
    /// explicit policy override.
    pub fn guarded_code_patch_with_policy(
        &self,
        patches: &[GuardedPatch],
        guarded_ranges: &[(u64, u64)],
        policy: WritePolicy,
    ) -> Result<()> {
        self.require_code_patch(policy)?;
        ensure!(!patches.is_empty(), "Patches must not be empty");
        self.process.check()?;

        let maps = self.process.maps()?;
        let ranges = super::writable_ranges(&maps, policy);
        for patch in patches {
            ensure!(
                !patch.bytes.is_empty() && patch.bytes.len() <= super::MAX_WRITE,
                "Patch size must be 1–{} bytes",
                super::MAX_WRITE
            );
            let end = patch
                .address
                .checked_add(patch.bytes.len() as u64)
                .context("Address overflow")?;
            let index = ranges.partition_point(|r| r.end <= patch.address);
            ensure!(
                patch.address != 0
                    && ranges
                        .get(index)
                        .is_some_and(|r| r.start <= patch.address && end <= r.end),
                AccessError::Missing(patch.address)
            );
        }

        #[cfg(target_os = "linux")]
        {
            let ptrace_patches: Vec<cheat_star_ptrace::CodePatch> = patches
                .iter()
                .map(|p| cheat_star_ptrace::CodePatch {
                    address: p.address,
                    expected: p.expected.clone(),
                    bytes: p.bytes.clone(),
                })
                .collect();
            cheat_star_ptrace::guarded_code_patch(
                self.process.pid,
                &ptrace_patches,
                guarded_ranges,
            )
            .map_err(map_ptrace_error)?;
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = guarded_ranges;
            anyhow::bail!(AccessError::Unsupported(
                "RIP-guarded code patching is only supported on Linux".into()
            ));
        }

        self.process.check()?;
        Ok(())
    }

    fn lock_named(&self) -> std::sync::MutexGuard<'_, NamedAllocations> {
        self.named_allocations
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }

    /// Look up a named Auto Assembler allocation (case-insensitive). Returns
    /// `None` when several scripts own a private cave with this name.
    pub fn named_allocation(&self, name: &str) -> Option<RemoteAllocation> {
        self.lock_named()
            .unambiguous(&name.trim().to_ascii_lowercase())
    }

    /// The cave `owner` means by `name`: its own, else a shared one, else the
    /// only one there is. `None` rather than a guess between other scripts.
    pub(crate) fn owned_allocation(
        &self,
        owner: CaveOwner,
        name: &str,
    ) -> Option<RemoteAllocation> {
        self.lock_named()
            .owned(owner, &name.trim().to_ascii_lowercase())
    }

    /// Follow table records whose keys changed, as when a copy is saved.
    #[cfg(feature = "gui")]
    pub fn rekey_caves(&self, keys: &BTreeMap<usize, usize>) {
        let owner = |owner| match owner {
            CaveOwner::Record(old) => CaveOwner::Record(keys.get(&old).copied().unwrap_or(old)),
            _ => owner,
        };
        let rename = |(old, name): (CaveOwner, String)| (owner(old), name);
        let mut named = self.lock_named();
        named.active = std::mem::take(&mut named.active)
            .into_iter()
            .map(|(key, cave)| (rename(key), cave))
            .collect();
        named.freed = std::mem::take(&mut named.freed)
            .into_iter()
            .map(rename)
            .collect();
        named.hooks = std::mem::take(&mut named.hooks)
            .into_iter()
            .map(|((old, address), bytes)| ((owner(old), address), bytes))
            .collect();
    }

    pub(crate) fn record_hooks(&self, owner: CaveOwner, patches: &[crate::compat::AaPatch]) {
        let mut named = self.lock_named();
        for patch in patches {
            // Enabling twice must not mistake our own jump for the original.
            let key = (owner, patch.address);
            let original = || patch.original.clone();
            named.hooks.entry(key).or_insert_with(original);
        }
    }

    pub(crate) fn forget_hooks(&self, owner: CaveOwner, patches: &[crate::compat::AaPatch]) {
        let mut named = self.lock_named();
        for patch in patches {
            named.hooks.remove(&(owner, patch.address));
        }
    }

    /// What every active script replaced, whoever owns it.
    pub(crate) fn hook_originals(&self) -> Vec<(u64, Vec<u8>)> {
        let named = self.lock_named();
        named
            .hooks
            .iter()
            .map(|(&(_, address), bytes)| (address, bytes.clone()))
            .collect()
    }

    /// Executable mappings inside `span`.
    pub fn code_ranges(&self, span: std::ops::Range<u64>) -> Result<Vec<std::ops::Range<u64>>> {
        let maps = self.process.maps()?;
        Ok(super::readable(&maps)
            .filter(|r| r.permissions.contains('x'))
            .map(|r| r.span.start.max(span.start)..r.span.end.min(span.end))
            .filter(|r| r.start < r.end)
            .collect())
    }

    pub(crate) fn hook_original(&self, owner: CaveOwner, address: u64) -> Option<Vec<u8>> {
        self.lock_named().hooks.get(&(owner, address)).cloned()
    }

    /// The `globalalloc` cave called `name`.
    pub(crate) fn shared_allocation(&self, name: &str) -> Option<RemoteAllocation> {
        self.lock_named()
            .active
            .get(&(CaveOwner::Shared, name.trim().to_ascii_lowercase()))
            .copied()
    }

    /// Record a named cave so its owner's `[DISABLE]` can find and free it.
    pub(crate) fn record_named_allocation(
        &self,
        owner: CaveOwner,
        name: &str,
        address: u64,
        size: usize,
    ) {
        let key = (owner, name.trim().to_ascii_lowercase());
        let mut named = self.lock_named();
        named.freed.remove(&key);
        named.active.insert(key, RemoteAllocation { address, size });
    }

    /// Whether `owner`'s cave `name` was already freed. This keeps `[DISABLE]`
    /// retries after `Busy` idempotent without silently ignoring typos.
    pub(crate) fn was_named_allocation_freed(&self, owner: CaveOwner, name: &str) -> bool {
        let name = name.trim().to_ascii_lowercase();
        let named = self.lock_named();
        named.freed.contains(&(owner, name.clone()))
            || named.freed.contains(&(CaveOwner::Shared, name.clone()))
            || matches!(owner, CaveOwner::Script(_))
                && named.freed.iter().any(|(_, key)| *key == name)
                && !named.active.keys().any(|(_, key)| *key == name)
    }

    /// Private caves of `owner`, as freed by `dealloc(*)`.
    pub(crate) fn owned_allocations(&self, owner: CaveOwner) -> Vec<(String, RemoteAllocation)> {
        self.lock_named()
            .active
            .iter()
            .filter(|((o, _), _)| *o == owner)
            .map(|((_, name), &alloc)| (name.clone(), alloc))
            .collect()
    }

    /// Return whether `address` is currently an active tracked remote allocation.
    pub fn has_remote_allocation(&self, address: u64) -> bool {
        self.remote_allocations
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .active
            .contains_key(&address)
    }

    /// Return whether `[address, end)` is fully contained inside an active
    /// remote allocation (code/data cave) created by this session.
    pub(crate) fn in_remote_allocation(&self, address: u64, end: u64) -> bool {
        if address == 0 || end <= address {
            return false;
        }
        let guard = self
            .remote_allocations
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        guard
            .active
            .range(..=address)
            .next_back()
            .is_some_and(|(&start, &size)| {
                start
                    .checked_add(size as u64)
                    .is_some_and(|alloc_end| end <= alloc_end)
            })
    }

    /// Return all currently tracked remote allocations owned by this session.
    pub fn remote_allocations(&self) -> Vec<RemoteAllocation> {
        self.remote_allocations
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .active
            .iter()
            .map(|(&address, &size)| RemoteAllocation { address, size })
            .collect()
    }

    /// Return all currently tracked named Auto Assembler allocations on this
    /// session. A name appears once per script that owns a cave called so.
    pub fn named_allocations(&self) -> Vec<(String, RemoteAllocation)> {
        self.lock_named()
            .active
            .iter()
            .map(|((_, name), &alloc)| (name.clone(), alloc))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    #[cfg(target_os = "linux")]
    #[test]
    fn maps_process_replaced_to_access_error_replaced() {
        let err = map_ptrace_error(cheat_star_ptrace::PtraceError::ProcessReplaced);
        assert_eq!(
            err.downcast_ref::<AccessError>(),
            Some(&AccessError::Replaced)
        );
    }

    #[test]
    fn record_cave_lookup_never_reaches_another_records_private_cave() {
        let mut named = NamedAllocations::default();
        let cave_a = RemoteAllocation {
            address: 0x1000,
            size: 4096,
        };
        let shared = RemoteAllocation {
            address: 0x2000,
            size: 4096,
        };
        named
            .active
            .insert((CaveOwner::Record(1), "newmem".into()), cave_a);
        named
            .active
            .insert((CaveOwner::Shared, "sharedmem".into()), shared);

        // Record 1 sees its own private cave and the shared cave.
        assert_eq!(named.owned(CaveOwner::Record(1), "newmem"), Some(cave_a));
        assert_eq!(named.owned(CaveOwner::Record(1), "sharedmem"), Some(shared));

        // Record 2 must NEVER resolve Record 1's private cave, even when unambiguous.
        assert_eq!(named.owned(CaveOwner::Record(2), "newmem"), None);
        // Record 2 CAN resolve a shared `globalalloc` cave.
        assert_eq!(named.owned(CaveOwner::Record(2), "sharedmem"), Some(shared));

        // Loose CLI/Lua scripts with different enable/disable text hashes still
        // resolve an unambiguous cave.
        assert_eq!(named.owned(CaveOwner::Script(42), "newmem"), Some(cave_a));
    }

    #[test]
    fn reservation_releases_on_drop_and_prevents_concurrent_cap_overshoot() {
        let budget = Arc::new(Mutex::new(RemoteAllocBudget::default()));
        // Pre-fill 3 x 16 MiB = 48 MiB active, leaving room for exactly one more 16 MiB chunk.
        for i in 0..3u64 {
            let r = AllocationReservation::acquire(&budget, MAX_REMOTE_SIZE).unwrap();
            r.commit(0x1000_0000 + i * 0x0200_0000, MAX_REMOTE_SIZE);
        }

        // Dropping an uncommitted reservation releases its reserved count and bytes.
        {
            let _dropped = AllocationReservation::acquire(&budget, MAX_REMOTE_SIZE).unwrap();
            let guard = budget.lock().unwrap();
            assert_eq!(guard.reserved_count, 1);
            assert_eq!(guard.reserved_bytes, MAX_REMOTE_SIZE);
        }
        {
            let guard = budget.lock().unwrap();
            assert_eq!(guard.reserved_count, 0);
            assert_eq!(guard.reserved_bytes, 0);
        }

        // Two concurrent threads race for the last 16 MiB slot: strictly one succeeds.
        let barrier = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        for idx in 0..2u64 {
            let b = Arc::clone(&budget);
            let bar = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                bar.wait();
                match AllocationReservation::acquire(&b, MAX_REMOTE_SIZE) {
                    Ok(res) => {
                        std::thread::yield_now();
                        res.commit(0x5000_0000 + idx * 0x0200_0000, MAX_REMOTE_SIZE);
                        true
                    }
                    Err(_) => false,
                }
            }));
        }
        let successes = handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .filter(|&ok| ok)
            .count();
        assert_eq!(
            successes, 1,
            "exactly one thread must fit in remaining budget"
        );
        let guard = budget.lock().unwrap();
        assert_eq!(guard.reserved_count, 0);
        assert_eq!(guard.reserved_bytes, 0);
        assert_eq!(guard.active.len(), 4);
        let total_bytes: usize = guard.active.values().sum();
        assert_eq!(total_bytes, MAX_TOTAL_REMOTE_BYTES);
    }

    #[test]
    fn reservation_enforces_concurrent_allocation_count_limit() {
        let budget = Arc::new(Mutex::new(RemoteAllocBudget::default()));
        for i in 0..(MAX_REMOTE_ALLOCATIONS - 1) {
            let r = AllocationReservation::acquire(&budget, 4096).unwrap();
            r.commit(0x1000_0000 + (i as u64) * 0x1000, 4096);
        }
        let barrier = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        for idx in 0..2u64 {
            let b = Arc::clone(&budget);
            let bar = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                bar.wait();
                match AllocationReservation::acquire(&b, 4096) {
                    Ok(res) => {
                        std::thread::yield_now();
                        res.commit(0x8000_0000 + idx * 0x1000, 4096);
                        true
                    }
                    Err(_) => false,
                }
            }));
        }
        let successes = handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .filter(|&ok| ok)
            .count();
        assert_eq!(successes, 1);
        let guard = budget.lock().unwrap();
        assert_eq!(guard.active.len(), MAX_REMOTE_ALLOCATIONS);
        assert_eq!(guard.reserved_count, 0);
    }
}
