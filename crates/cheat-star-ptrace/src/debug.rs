//! Hardware breakpoints and data watchpoints (`DR0`–`DR7`) over Linux `ptrace`.
//!
//! Uses `PTRACE_SEIZE` + `PTRACE_O_TRACECLONE` + `PTRACE_O_TRACEEXEC` so newly
//! spawned threads automatically inherit hardware breakpoints before running
//! user code and `execve(2)` transitions are detected cleanly, preserves
//! external job-control group-stops via `PTRACE_LISTEN`, polls individual
//! tracked TIDs via `waitpid(tid, ..., __WALL | WNOHANG)` (never `waitpid(-1)`),
//! and cleanly clears `DR0`–`DR3`/`DR6`/`DR7` on every thread before detaching.

use crate::error::PtraceError;

/// Hardware breakpoint / watchpoint trigger condition (x86-64 `DR7` `R/W` bits).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WatchKind {
    /// Break on instruction execution (`R/W = 0b00`, requires [`WatchSize::Byte1`]).
    Execute,
    /// Break on data writes (`R/W = 0b01`).
    Write,
    /// Break on data reads or writes (`R/W = 0b11`).
    ReadWrite,
}

/// Hardware watchpoint length in bytes (x86-64 `DR7` `LEN` bits).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WatchSize {
    Byte1,
    Byte2,
    Byte4,
    Byte8,
}

impl WatchSize {
    /// Returns the size in bytes.
    pub const fn bytes(self) -> u64 {
        match self {
            Self::Byte1 => 1,
            Self::Byte2 => 2,
            Self::Byte4 => 4,
            Self::Byte8 => 8,
        }
    }
}

/// General-purpose `x86_64` register snapshot captured at a hardware breakpoint hit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Registers {
    pub rip: u64,
    pub rsp: u64,
    pub rbp: u64,
    pub rax: u64,
    pub rbx: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    pub eflags: u64,
    pub cs: u64,
}

/// Aggregated hit record for a unique `(rip, slot)` pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WatchHit {
    pub rip: u64,
    pub slot: u8,
    pub count: u64,
    pub last_tid: u32,
    pub registers: Registers,
}

/// Configuration for [`HwWatcher::start`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WatchConfig {
    pub address: u64,
    pub kind: WatchKind,
    pub size: WatchSize,
    pub max_unique_rips: usize,
}

impl WatchConfig {
    /// Validates x86-64 hardware breakpoint address alignment and `Execute` size rules.
    pub fn validate(&self) -> Result<(), PtraceError> {
        if self.address == 0 {
            return Err(PtraceError::InvalidArgument(
                "watchpoint address must be non-zero".into(),
            ));
        }
        if self.kind == WatchKind::Execute && self.size != WatchSize::Byte1 {
            return Err(PtraceError::InvalidArgument(
                "x86-64 execute breakpoints require WatchSize::Byte1".into(),
            ));
        }
        let align = self.size.bytes();
        if !self.address.is_multiple_of(align) {
            return Err(PtraceError::InvalidArgument(format!(
                "watchpoint address {:#x} is not aligned to {} bytes",
                self.address, align
            )));
        }
        Ok(())
    }
}

/// General-purpose register referenced by a decoded x86/x86-64 memory operand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GpReg {
    Rax,
    Rbx,
    Rcx,
    Rdx,
    Rsi,
    Rdi,
    Rbp,
    Rsp,
    R8,
    R9,
    R10,
    R11,
    R12,
    R13,
    R14,
    R15,
    Eax,
    Ebx,
    Ecx,
    Edx,
    Esi,
    Edi,
    Ebp,
    Esp,
    R8d,
    R9d,
    R10d,
    R11d,
    R12d,
    R13d,
    R14d,
    R15d,
    Ax,
    Bx,
    Cx,
    Dx,
    Si,
    Di,
    Bp,
    Sp,
    /// Index of `xlatb`.
    Al,
}

impl GpReg {
    /// Reads this register's value from `regs`, applying 32-bit or 16-bit masking
    /// for sub-registers.
    pub const fn read(self, regs: &Registers) -> u64 {
        match self {
            Self::Rax => regs.rax,
            Self::Rbx => regs.rbx,
            Self::Rcx => regs.rcx,
            Self::Rdx => regs.rdx,
            Self::Rsi => regs.rsi,
            Self::Rdi => regs.rdi,
            Self::Rbp => regs.rbp,
            Self::Rsp => regs.rsp,
            Self::R8 => regs.r8,
            Self::R9 => regs.r9,
            Self::R10 => regs.r10,
            Self::R11 => regs.r11,
            Self::R12 => regs.r12,
            Self::R13 => regs.r13,
            Self::R14 => regs.r14,
            Self::R15 => regs.r15,
            Self::Eax => regs.rax & 0xFFFF_FFFF,
            Self::Ebx => regs.rbx & 0xFFFF_FFFF,
            Self::Ecx => regs.rcx & 0xFFFF_FFFF,
            Self::Edx => regs.rdx & 0xFFFF_FFFF,
            Self::Esi => regs.rsi & 0xFFFF_FFFF,
            Self::Edi => regs.rdi & 0xFFFF_FFFF,
            Self::Ebp => regs.rbp & 0xFFFF_FFFF,
            Self::Esp => regs.rsp & 0xFFFF_FFFF,
            Self::R8d => regs.r8 & 0xFFFF_FFFF,
            Self::R9d => regs.r9 & 0xFFFF_FFFF,
            Self::R10d => regs.r10 & 0xFFFF_FFFF,
            Self::R11d => regs.r11 & 0xFFFF_FFFF,
            Self::R12d => regs.r12 & 0xFFFF_FFFF,
            Self::R13d => regs.r13 & 0xFFFF_FFFF,
            Self::R14d => regs.r14 & 0xFFFF_FFFF,
            Self::R15d => regs.r15 & 0xFFFF_FFFF,
            Self::Ax => regs.rax & 0xFFFF,
            Self::Bx => regs.rbx & 0xFFFF,
            Self::Cx => regs.rcx & 0xFFFF,
            Self::Dx => regs.rdx & 0xFFFF,
            Self::Si => regs.rsi & 0xFFFF,
            Self::Di => regs.rdi & 0xFFFF,
            Self::Bp => regs.rbp & 0xFFFF,
            Self::Sp => regs.rsp & 0xFFFF,
            Self::Al => regs.rax & 0xFF,
        }
    }
}

/// Optional segment base override for an x86/x86-64 memory operand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SegmentReg {
    #[default]
    None,
    Fs,
    Gs,
}

/// Pre-decoded x86/x86-64 memory operand formula evaluated at each execute
/// breakpoint hit to compute the accessed address and optional base pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MemoryOperand {
    pub base: Option<GpReg>,
    pub index: Option<GpReg>,
    /// SIB index scale (`1`, `2`, `4`, or `8`).
    pub scale: u8,
    pub displacement: i64,
    pub segment: SegmentReg,
    /// Effective address width in bits (`16`, `32`, or `64`).
    pub address_size: u8,
    /// True when the operand is `RIP`/`EIP`-relative.
    pub ip_relative: bool,
    /// Encoded instruction length in bytes (added to `RIP` when `ip_relative` is true).
    pub instruction_len: u8,
}

impl MemoryOperand {
    /// Validates SIB scale and address-size width.
    pub fn validate(&self) -> Result<(), PtraceError> {
        if !matches!(self.scale, 1 | 2 | 4 | 8) {
            return Err(PtraceError::InvalidArgument(format!(
                "invalid memory operand scale {}; expected 1, 2, 4, or 8",
                self.scale
            )));
        }
        if !matches!(self.address_size, 16 | 32 | 64) {
            return Err(PtraceError::InvalidArgument(format!(
                "invalid memory operand address size {}; expected 16, 32, or 64",
                self.address_size
            )));
        }
        Ok(())
    }

    const fn mask_offset(&self, value: u64) -> u64 {
        match self.address_size {
            16 => value & 0xFFFF,
            32 => value & 0xFFFF_FFFF,
            _ => value,
        }
    }

    /// Evaluates `(effective_address, base_pointer)` for `regs` with the
    /// thread's `fs_base` and `gs_base` MSR values.
    pub fn evaluate(&self, regs: &Registers, fs_base: u64, gs_base: u64) -> (u64, Option<u64>) {
        let seg_base = match self.segment {
            SegmentReg::None => 0,
            SegmentReg::Fs => fs_base,
            SegmentReg::Gs => gs_base,
        };
        if self.ip_relative {
            let next_ip = regs.rip.wrapping_add(u64::from(self.instruction_len));
            let offset = self.mask_offset(next_ip.wrapping_add_signed(self.displacement));
            return (seg_base.wrapping_add(offset), None);
        }
        let base_raw = self.base.map_or(0, |r| r.read(regs));
        let index_raw = self.index.map_or(0, |r| r.read(regs));
        let scaled = index_raw.wrapping_mul(u64::from(self.scale));
        let offset = self.mask_offset(
            base_raw
                .wrapping_add(scaled)
                .wrapping_add_signed(self.displacement),
        );
        let base_ptr = self
            .base
            .map(|_| seg_base.wrapping_add(self.mask_offset(base_raw)));
        (seg_base.wrapping_add(offset), base_ptr)
    }
}

/// Aggregated hit record for a unique memory address accessed by a watched instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddressHit {
    pub address: u64,
    pub base: Option<u64>,
    pub count: u64,
    pub last_tid: u32,
    pub registers: Registers,
}

/// Point-in-time snapshot of unique memory addresses accessed by an instruction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddressSnapshot {
    pub hits: Vec<AddressHit>,
    pub total_hits: u64,
    pub truncated: bool,
    pub active: bool,
    pub error: Option<String>,
}

/// Point-in-time snapshot of hardware breakpoint hits from [`HwWatcher::hits`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchSnapshot {
    pub hits: Vec<WatchHit>,
    pub total_hits: u64,
    pub truncated: bool,
    pub active: bool,
    pub error: Option<String>,
}

/// Encodes x86-64 `DR7` control bits for hardware debug register `slot` (`0..=3`).
///
/// Follows Intel SDM Vol. 3B §17.2.4:
/// - Local enable `L<slot>` = bit `2 * slot`
/// - `R/W<slot>` at bits `16 + 4 * slot`: Execute=`0b00`, Write=`0b01`, ReadWrite=`0b11`
/// - `LEN<slot>` at bits `18 + 4 * slot`: Byte1=`0b00`, Byte2=`0b01`, Byte8=`0b10`, Byte4=`0b11`
pub fn encode_dr7(slot: u8, kind: WatchKind, size: WatchSize) -> Result<u64, PtraceError> {
    if slot > 3 {
        return Err(PtraceError::InvalidArgument(format!(
            "debug register slot {slot} out of range (0..=3)"
        )));
    }
    if kind == WatchKind::Execute && size != WatchSize::Byte1 {
        return Err(PtraceError::InvalidArgument(
            "x86-64 execute breakpoints require WatchSize::Byte1".into(),
        ));
    }
    let rw_bits: u64 = match kind {
        WatchKind::Execute => 0b00,
        WatchKind::Write => 0b01,
        WatchKind::ReadWrite => 0b11,
    };
    let len_bits: u64 = match size {
        WatchSize::Byte1 => 0b00,
        WatchSize::Byte2 => 0b01,
        WatchSize::Byte8 => 0b10,
        WatchSize::Byte4 => 0b11,
    };
    let s = u64::from(slot);
    let enable = 1u64 << (2 * s);
    let ctrl = (rw_bits << (16 + 4 * s)) | (len_bits << (18 + 4 * s));
    Ok(enable | ctrl)
}

/// Encodes combined x86-64 `DR7` control bits for `1..=4` hardware debug
/// register slots (`DR0`..=`DR3`).
///
/// Validates each [`WatchConfig`], rejects empty slices, slices with more than
/// 4 entries, and duplicate `(address, kind, size)` configurations.
pub fn encode_dr7_slots(configs: &[WatchConfig]) -> Result<u64, PtraceError> {
    if configs.is_empty() || configs.len() > 4 {
        return Err(PtraceError::InvalidArgument(format!(
            "expected 1..=4 watchpoint configs, got {}",
            configs.len()
        )));
    }
    let mut dr7 = 0u64;
    for (slot, cfg) in configs.iter().enumerate() {
        cfg.validate()?;
        if configs[..slot].iter().any(|prev| {
            prev.address == cfg.address && prev.kind == cfg.kind && prev.size == cfg.size
        }) {
            return Err(PtraceError::InvalidArgument(format!(
                "duplicate watchpoint configuration at {:#x}",
                cfg.address
            )));
        }
        dr7 |= encode_dr7(slot as u8, cfg.kind, cfg.size)?;
    }
    Ok(dr7)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) mod imp {
    use std::collections::{BTreeMap, HashMap, HashSet};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use crate::debug::{
        AddressHit, AddressSnapshot, MemoryOperand, Registers, WatchConfig, WatchHit, WatchKind,
        WatchSize, WatchSnapshot, encode_dr7_slots,
    };
    use crate::error::PtraceError;
    use crate::lock::PidGuard;
    use crate::sys::{
        WaitOutcome, await_stop, hardware_trap_queued, is_group_stop_signal,
        pending_delivery_signal, ptrace_cont, ptrace_detach, ptrace_get_debugreg,
        ptrace_geteventmsg, ptrace_getregs, ptrace_interrupt, ptrace_listen, ptrace_seize,
        ptrace_set_debugreg, ptrace_setoptions, ptrace_setregs, stopped_by_hardware_trap,
        waitpid_tid_nohang,
    };

    pub(crate) const STOP_TIMEOUT: Duration = Duration::from_millis(1000);
    const TEARDOWN_STOP_TIMEOUT: Duration = Duration::from_secs(3);
    const MIN_IDLE_POLL_SLEEP: Duration = Duration::from_micros(250);
    const MAX_IDLE_POLL_SLEEP: Duration = Duration::from_millis(4);
    pub(crate) const EFLAGS_RF: u64 = 1 << 16;

    pub(crate) fn registers_from_libc(r: &libc::user_regs_struct) -> Registers {
        Registers {
            rip: r.rip,
            rsp: r.rsp,
            rbp: r.rbp,
            rax: r.rax,
            rbx: r.rbx,
            rcx: r.rcx,
            rdx: r.rdx,
            rsi: r.rsi,
            rdi: r.rdi,
            r8: r.r8,
            r9: r.r9,
            r10: r.r10,
            r11: r.r11,
            r12: r.r12,
            r13: r.r13,
            r14: r.r14,
            r15: r.r15,
            eflags: r.eflags,
            cs: r.cs,
        }
    }

    #[derive(Default)]
    struct SharedState {
        hits: HashMap<(u64, u8), WatchHit>,
        slot_unique_counts: [usize; 4],
        total_hits: u64,
        truncated: bool,
        active: bool,
        error: Option<String>,
    }

    #[derive(Default)]
    struct AddressSharedState {
        hits: HashMap<u64, AddressHit>,
        total_hits: u64,
        truncated: bool,
        active: bool,
        error: Option<String>,
    }

    enum HitCollector {
        ByRip(Arc<Mutex<SharedState>>),
        ByAddress {
            operand: MemoryOperand,
            max_unique_addresses: usize,
            state: Arc<Mutex<AddressSharedState>>,
        },
    }

    impl HitCollector {
        fn set_active(&self, active: bool) {
            match self {
                Self::ByRip(state) => {
                    let mut guard = state
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard.active = active;
                }
                Self::ByAddress { state, .. } => {
                    let mut guard = state
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard.active = active;
                }
            }
        }

        fn finish(&self, final_err: Option<&PtraceError>) {
            match self {
                Self::ByRip(state) => {
                    let mut guard = state
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard.active = false;
                    if let Some(e) = final_err {
                        guard.error = Some(e.to_string());
                    }
                }
                Self::ByAddress { state, .. } => {
                    let mut guard = state
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard.active = false;
                    if let Some(e) = final_err {
                        guard.error = Some(e.to_string());
                    }
                }
            }
        }

        fn record(
            &self,
            slot: u8,
            max_unique_rips: usize,
            tid: u32,
            regs: &libc::user_regs_struct,
        ) {
            match self {
                Self::ByRip(state) => record_hit(state, slot, max_unique_rips, tid, regs),
                Self::ByAddress {
                    operand,
                    max_unique_addresses,
                    state,
                } => record_address_hit(state, *operand, *max_unique_addresses, tid, regs),
            }
        }
    }

    #[derive(Clone, Copy, Debug)]
    pub(crate) struct TrackedTid {
        pub(crate) programmed: bool,
        pub(crate) stopped: bool,
        pub(crate) pending_signal: libc::c_int,
        pub(crate) group_stopped: bool,
        /// A single step may still raise its `SIGTRAP`.
        pub(crate) stepping: bool,
    }

    fn program_dr(tid: u32, configs: &[WatchConfig], dr7: u64) -> Result<(), PtraceError> {
        for (slot, cfg) in configs.iter().enumerate() {
            ptrace_set_debugreg(tid, slot, cfg.address)?;
        }
        ptrace_set_debugreg(tid, 6, 0)?;
        ptrace_set_debugreg(tid, 7, dr7)?;
        Ok(())
    }

    fn clear_dr(tid: u32, slot_count: usize) -> Result<(), PtraceError> {
        // Disable DR7 first so no hardware breakpoint can re-fire, then clear DR0..DR(n-1) & DR6.
        let mut res = ptrace_set_debugreg(tid, 7, 0);
        for slot in 0..slot_count {
            res = res.and(ptrace_set_debugreg(tid, slot, 0));
        }
        res.and(ptrace_set_debugreg(tid, 6, 0))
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

    /// Whether a thread is gone or only waits to be reaped.
    fn thread_ended(pid: u32, tid: u32) -> bool {
        match std::fs::read_to_string(format!("/proc/{pid}/task/{tid}/stat")) {
            // The name before the state may itself contain parentheses.
            Ok(stat) => stat
                .rsplit_once(") ")
                .is_some_and(|(_, rest)| rest.starts_with(['Z', 'X'])),
            Err(e) => matches!(PtraceError::from_proc_io(e), PtraceError::ProcessExited),
        }
    }

    /// Stops all tracked threads in parallel, clears `DR0`–`DR(n-1)`/`DR6`/`DR7`,
    /// and detaches cleanly while preserving pending signals (including external
    /// job-control group-stops interrupted out of `PTRACE_LISTEN`).
    ///
    /// Note: Linux `PTRACE_DETACH` requires a ptrace-stopped tracee. Threads
    /// stuck in uninterruptible sleep (`D`-state) past [`TEARDOWN_STOP_TIMEOUT`]
    /// cannot be detached by the kernel until they leave `D`-state; in that case
    /// all other stopped threads are detached and [`PtraceError::Timeout`] is
    /// returned.
    pub(crate) fn detach_all_cleanly(
        tracked: &mut BTreeMap<u32, TrackedTid>,
        slot_count: usize,
    ) -> Result<(), PtraceError> {
        let active_mask = (1u64 << slot_count) - 1;
        let mut first_err: Option<PtraceError> = None;
        let mut seen: HashSet<u32> = tracked.keys().copied().collect();
        let mut ready: Vec<(u32, TrackedTid)> = Vec::with_capacity(tracked.len());
        let mut pending: BTreeMap<u32, TrackedTid> = BTreeMap::new();
        let mut to_interrupt: Vec<(u32, TrackedTid)> = Vec::new();

        for (tid, info) in std::mem::take(tracked) {
            if info.stopped {
                ready.push((tid, info));
            } else {
                to_interrupt.push((tid, info));
            }
        }

        let interrupt_batch = |batch: &mut Vec<(u32, TrackedTid)>,
                               ready: &mut Vec<(u32, TrackedTid)>,
                               pending: &mut BTreeMap<u32, TrackedTid>,
                               seen: &mut HashSet<u32>,
                               first_err: &mut Option<PtraceError>| {
            let mut i = 0;
            while i < batch.len() {
                let (tid, mut info) = batch[i];
                i += 1;
                match waitpid_tid_nohang(tid) {
                    Ok(WaitOutcome::Stopped(st)) => {
                        info.stopped = true;
                        inspect_shutdown_stop(tid, st, active_mask, &mut info, batch, seen);
                        ready.push((tid, info));
                    }
                    Ok(WaitOutcome::Exited) | Err(PtraceError::ProcessExited) => {}
                    Ok(WaitOutcome::StillRunning) => match ptrace_interrupt(tid) {
                        Ok(()) => {
                            pending.insert(tid, info);
                        }
                        Err(PtraceError::ProcessExited) => {}
                        Err(e) => {
                            if first_err.is_none() {
                                *first_err = Some(e);
                            }
                        }
                    },
                    Err(e) => {
                        if first_err.is_none() {
                            *first_err = Some(e);
                        }
                    }
                }
            }
            batch.clear();
        };

        let poll_pending = |pending: &mut BTreeMap<u32, TrackedTid>,
                            ready: &mut Vec<(u32, TrackedTid)>,
                            newly_cloned: &mut Vec<(u32, TrackedTid)>,
                            seen: &mut HashSet<u32>,
                            first_err: &mut Option<PtraceError>| {
            let tids: Vec<u32> = pending.keys().copied().collect();
            for tid in tids {
                match waitpid_tid_nohang(tid) {
                    Ok(WaitOutcome::StillRunning) => {}
                    Ok(WaitOutcome::Exited) | Err(PtraceError::ProcessExited) => {
                        pending.remove(&tid);
                    }
                    Ok(WaitOutcome::Stopped(st)) => {
                        if let Some(mut info) = pending.remove(&tid) {
                            info.stopped = true;
                            inspect_shutdown_stop(
                                tid,
                                st,
                                active_mask,
                                &mut info,
                                newly_cloned,
                                seen,
                            );
                            ready.push((tid, info));
                        }
                    }
                    Err(e) => {
                        pending.remove(&tid);
                        if first_err.is_none() {
                            *first_err = Some(e);
                        }
                    }
                }
            }
        };

        // Phase 1: Reap any already-queued stops and send `PTRACE_INTERRUPT`
        // to all `!stopped` threads in parallel.
        interrupt_batch(
            &mut to_interrupt,
            &mut ready,
            &mut pending,
            &mut seen,
            &mut first_err,
        );

        // Phase 2: Wait for all pending threads under a single shared
        // `TEARDOWN_STOP_TIMEOUT` deadline (including any late clones).
        let deadline = Instant::now() + TEARDOWN_STOP_TIMEOUT;
        loop {
            if !to_interrupt.is_empty() {
                interrupt_batch(
                    &mut to_interrupt,
                    &mut ready,
                    &mut pending,
                    &mut seen,
                    &mut first_err,
                );
            }
            if pending.is_empty() {
                break;
            }
            poll_pending(
                &mut pending,
                &mut ready,
                &mut to_interrupt,
                &mut seen,
                &mut first_err,
            );
            if !to_interrupt.is_empty() {
                continue;
            }
            if pending.is_empty() {
                break;
            }
            if Instant::now() >= deadline {
                // One final non-blocking pass before giving up on threads stuck in D-state.
                poll_pending(
                    &mut pending,
                    &mut ready,
                    &mut to_interrupt,
                    &mut seen,
                    &mut first_err,
                );
                if !to_interrupt.is_empty() {
                    interrupt_batch(
                        &mut to_interrupt,
                        &mut ready,
                        &mut pending,
                        &mut seen,
                        &mut first_err,
                    );
                    poll_pending(
                        &mut pending,
                        &mut ready,
                        &mut to_interrupt,
                        &mut seen,
                        &mut first_err,
                    );
                }
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }

        if !pending.is_empty() && first_err.is_none() {
            first_err = Some(PtraceError::Timeout);
        }

        // Phase 3: Clear DR0..DR(n-1)/DR6/DR7 and detach every stopped thread.
        // A thread that hits `PTRACE_EVENT_CLONE` while draining a queued hit
        // appends its child here so no auto-attached thread is left behind.
        let mut detach_queue: std::collections::VecDeque<(u32, TrackedTid)> = ready.into();
        while let Some((tid, mut info)) = detach_queue.pop_front() {
            let mut late_clones = Vec::new();
            let drained = clear_dr(tid, slot_count).and_then(|()| {
                discard_queued_hits(tid, &mut info, active_mask, &mut late_clones, &mut seen)
            });
            for (child_tid, child_info) in late_clones {
                match await_stop(child_tid, STOP_TIMEOUT) {
                    Ok(st) => {
                        let mut cinfo = child_info;
                        cinfo.stopped = true;
                        let mut unused = Vec::new();
                        inspect_shutdown_stop(
                            child_tid,
                            st,
                            active_mask,
                            &mut cinfo,
                            &mut unused,
                            &mut seen,
                        );
                        detach_queue.push_back((child_tid, cinfo));
                    }
                    Err(PtraceError::ProcessExited) => {}
                    Err(e) => {
                        if first_err.is_none() {
                            first_err = Some(e);
                        }
                    }
                }
            }
            if let Err(e) = drained
                && !matches!(e, PtraceError::ProcessExited)
            {
                if first_err.is_none() {
                    first_err = Some(e);
                }
                // If `discard_queued_hits` resumed the thread and timed out
                // (e.g. `SIGTRAP` is blocked in the thread's signal mask),
                // re-stop it before detaching so `PTRACE_DETACH` does not fail
                // with `ESRCH` and leave the thread seized.
                if !info.stopped {
                    let _ = ptrace_interrupt(tid);
                    if let Ok(st) = await_stop(tid, STOP_TIMEOUT) {
                        info.stopped = true;
                        let mut unused = Vec::new();
                        inspect_shutdown_stop(
                            tid,
                            st,
                            active_mask,
                            &mut info,
                            &mut unused,
                            &mut seen,
                        );
                    }
                }
            }
            if let Err(e) = ptrace_detach(tid, info.pending_signal)
                && !matches!(e, PtraceError::ProcessExited)
                && first_err.is_none()
            {
                first_err = Some(e);
            }
        }

        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Takes the `SIGTRAP` of our own breakpoint out of the queue of a stopped
    /// thread whose debug registers are already clear.
    ///
    /// The kernel reports `PTRACE_INTERRUPT` and group-stops before queued
    /// signals. A hit just before such a stop is therefore still queued, and
    /// would kill the game once nobody traces it. The thread takes the signal
    /// before it runs any more of its own code.
    fn discard_queued_hits(
        tid: u32,
        info: &mut TrackedTid,
        active_mask: u64,
        newly_cloned: &mut Vec<(u32, TrackedTid)>,
        seen: &mut HashSet<u32>,
    ) -> Result<(), PtraceError> {
        const MAX_DRAIN_STEPS: usize = 16;
        for _ in 0..MAX_DRAIN_STEPS {
            if !hardware_trap_queued(tid)? {
                return Ok(());
            }
            // On detach the kernel itself puts the thread back into a
            // group-stop, unless SIGCONT ended it in the meantime.
            if std::mem::take(&mut info.group_stopped) {
                info.pending_signal = 0;
            }
            info.stopped = false;
            ptrace_cont(tid, 0)?;
            let status = await_stop(tid, STOP_TIMEOUT)?;
            info.stopped = true;
            let prev_signal = info.pending_signal;
            inspect_shutdown_stop(tid, status, active_mask, info, newly_cloned, seen);
            if info.pending_signal == 0 && prev_signal != 0 {
                info.pending_signal = prev_signal;
            }
        }
        Ok(())
    }

    /// Inspects a stop received while shutting down so that:
    /// 1. A hardware breakpoint `SIGTRAP` firing during teardown is swallowed
    ///    (never forwarded as a fatal `SIGTRAP` to the tracee!).
    /// 2. A `PTRACE_EVENT_CLONE` arriving during teardown adds the newly cloned
    ///    child to the teardown queue so it is also cleared and detached.
    /// 3. A `PTRACE_EVENT_EXEC` arriving during teardown clears `pending_signal`
    ///    so `SIGTRAP` is never forwarded.
    fn inspect_shutdown_stop(
        tid: u32,
        status: libc::c_int,
        active_mask: u64,
        info: &mut TrackedTid,
        newly_cloned: &mut Vec<(u32, TrackedTid)>,
        seen: &mut HashSet<u32>,
    ) {
        let event = (status >> 16) & 0xffff;
        let sig = libc::WSTOPSIG(status);
        info.group_stopped = event == libc::PTRACE_EVENT_STOP && is_group_stop_signal(sig);
        if event == libc::PTRACE_EVENT_CLONE {
            if let Ok(child) = ptrace_geteventmsg(tid)
                && let Ok(child_tid) = u32::try_from(child)
                && child_tid > 0
                && seen.insert(child_tid)
            {
                newly_cloned.push((
                    child_tid,
                    TrackedTid {
                        programmed: false,
                        stopped: false,
                        pending_signal: 0,
                        group_stopped: false,
                        stepping: false,
                    },
                ));
            }
            info.pending_signal = 0;
        } else if event == libc::PTRACE_EVENT_EXEC {
            info.pending_signal = 0;
        } else if event == 0 && sig == libc::SIGTRAP {
            let dr6 = ptrace_get_debugreg(tid, 6).unwrap_or(0);
            if (dr6 & active_mask) != 0
                || info.stepping
                || stopped_by_hardware_trap(tid).unwrap_or(false)
            {
                // Our own breakpoint or step triggered right during shutdown.
                info.pending_signal = 0;
            } else {
                info.pending_signal = libc::SIGTRAP;
            }
        } else {
            info.pending_signal = pending_delivery_signal(status);
        }
    }

    pub(crate) fn initial_attach_and_arm(
        pid: u32,
        configs: &[WatchConfig],
        dr7: u64,
    ) -> Result<BTreeMap<u32, TrackedTid>, PtraceError> {
        let mut tracked: BTreeMap<u32, TrackedTid> = BTreeMap::new();
        let mut seen: HashSet<u32> = HashSet::new();
        let trace_opts = (libc::PTRACE_O_TRACECLONE | libc::PTRACE_O_TRACEEXEC) as libc::c_ulong;

        let res: Result<(), PtraceError> = (|| {
            // Phase 1: Seize and stop EVERY thread with `options = 0` first so no
            // thread can auto-attach an untracked clone child while we are still
            // enumerating `/proc/<pid>/task`.
            loop {
                let tids = enumerate_task_tids(pid)?;
                let mut added = false;

                for tid in tids {
                    if !seen.insert(tid) {
                        continue;
                    }
                    match ptrace_seize(tid, 0) {
                        Ok(()) => {}
                        Err(PtraceError::ProcessExited) => continue,
                        // The kernel also refuses a thread that is ending.
                        Err(PtraceError::PermissionDenied) if thread_ended(pid, tid) => continue,
                        Err(e) => return Err(e),
                    }
                    tracked.insert(
                        tid,
                        TrackedTid {
                            programmed: false,
                            stopped: false,
                            pending_signal: 0,
                            group_stopped: false,
                            stepping: false,
                        },
                    );
                    added = true;

                    match ptrace_interrupt(tid) {
                        Ok(()) => {}
                        Err(PtraceError::ProcessExited) => {
                            let _ = waitpid_tid_nohang(tid);
                            tracked.remove(&tid);
                            continue;
                        }
                        Err(e) => return Err(e),
                    }

                    match await_stop(tid, STOP_TIMEOUT) {
                        Ok(st) => {
                            let event = (st >> 16) & 0xffff;
                            let sig = libc::WSTOPSIG(st);
                            let info = tracked.get_mut(&tid).expect("inserted");
                            info.stopped = true;
                            info.pending_signal = pending_delivery_signal(st);
                            info.group_stopped =
                                event == libc::PTRACE_EVENT_STOP && is_group_stop_signal(sig);
                        }
                        Err(PtraceError::ProcessExited) => {
                            tracked.remove(&tid);
                        }
                        Err(e) => return Err(e),
                    }
                }

                if !added {
                    break;
                }
            }

            if tracked.is_empty() {
                return Err(PtraceError::ProcessExited);
            }

            // Phase 2: All threads are now simultaneously stopped. Enable
            // `PTRACE_O_TRACECLONE | PTRACE_O_TRACEEXEC` and program DR0..DR(n-1)/DR6/DR7
            // on every thread before resuming any thread.
            let tids: Vec<u32> = tracked.keys().copied().collect();
            for tid in tids {
                match ptrace_setoptions(tid, trace_opts)
                    .and_then(|()| program_dr(tid, configs, dr7))
                {
                    Ok(()) => {
                        if let Some(info) = tracked.get_mut(&tid) {
                            info.programmed = true;
                        }
                    }
                    Err(PtraceError::ProcessExited) => {
                        tracked.remove(&tid);
                    }
                    Err(e) => return Err(e),
                }
            }

            // Phase 3: Resume every seized thread, preserving external group-stops
            // via `PTRACE_LISTEN` and delivering any real pending signals.
            let tids: Vec<u32> = tracked.keys().copied().collect();
            for tid in tids {
                let info_copy = tracked[&tid];
                let resume_res = if info_copy.group_stopped {
                    ptrace_listen(tid)
                } else {
                    ptrace_cont(tid, info_copy.pending_signal)
                };
                match resume_res {
                    Ok(()) => {
                        if let Some(info) = tracked.get_mut(&tid) {
                            info.stopped = false;
                            info.pending_signal = 0;
                            info.group_stopped = false;
                        }
                    }
                    Err(PtraceError::ProcessExited) => {
                        tracked.remove(&tid);
                    }
                    Err(e) => return Err(e),
                }
            }

            Ok(())
        })();

        if let Err(err) = res {
            let _ = detach_all_cleanly(&mut tracked, configs.len());
            return Err(err);
        }
        Ok(tracked)
    }

    fn record_hit(
        state: &Mutex<SharedState>,
        slot: u8,
        max_unique_rips: usize,
        tid: u32,
        regs: &libc::user_regs_struct,
    ) {
        let mut guard = state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.total_hits = guard.total_hits.saturating_add(1);
        let key = (regs.rip, slot);
        if let Some(entry) = guard.hits.get_mut(&key) {
            entry.count = entry.count.saturating_add(1);
            entry.last_tid = tid;
            entry.registers = registers_from_libc(regs);
        } else if guard.slot_unique_counts[usize::from(slot)] < max_unique_rips {
            guard.slot_unique_counts[usize::from(slot)] += 1;
            guard.hits.insert(
                key,
                WatchHit {
                    rip: regs.rip,
                    slot,
                    count: 1,
                    last_tid: tid,
                    registers: registers_from_libc(regs),
                },
            );
        } else {
            guard.truncated = true;
        }
    }

    fn record_address_hit(
        state: &Mutex<AddressSharedState>,
        operand: MemoryOperand,
        max_unique_addresses: usize,
        tid: u32,
        regs: &libc::user_regs_struct,
    ) {
        let reg_snap = registers_from_libc(regs);
        let (address, base) = operand.evaluate(&reg_snap, regs.fs_base, regs.gs_base);
        let mut guard = state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.total_hits = guard.total_hits.saturating_add(1);
        if let Some(entry) = guard.hits.get_mut(&address) {
            entry.count = entry.count.saturating_add(1);
            entry.base = base;
            entry.last_tid = tid;
            entry.registers = reg_snap;
        } else if guard.hits.len() < max_unique_addresses {
            guard.hits.insert(
                address,
                AddressHit {
                    address,
                    base,
                    count: 1,
                    last_tid: tid,
                    registers: reg_snap,
                },
            );
        } else {
            guard.truncated = true;
        }
    }

    fn debugger_loop(
        pid: u32,
        configs: Vec<WatchConfig>,
        dr7: u64,
        collector: HitCollector,
        stop_flag: Arc<AtomicBool>,
        ready_tx: mpsc::SyncSender<Result<(), PtraceError>>,
    ) -> Result<(), PtraceError> {
        // Dropped last, once every thread is detached.
        let _armed = crate::exit::Armed::new();
        let stopping = || stop_flag.load(Ordering::Acquire) || crate::exit::leaving();
        let mut tracked = match initial_attach_and_arm(pid, &configs, dr7) {
            Ok(t) => t,
            Err(e) => {
                let _ = ready_tx.send(Err(e));
                return Ok(());
            }
        };

        collector.set_active(true);
        let _ = ready_tx.send(Ok(()));

        let active_mask = (1u64 << configs.len()) - 1;
        let mut runtime_err: Option<PtraceError> = None;
        let mut idle_sleep = MIN_IDLE_POLL_SLEEP;

        while !stopping() {
            if tracked.is_empty() {
                break;
            }
            let mut any_event = false;
            let tids: Vec<u32> = tracked.keys().copied().collect();

            for tid in tids {
                if stopping() {
                    break;
                }
                match waitpid_tid_nohang(tid) {
                    Ok(WaitOutcome::StillRunning) => continue,
                    Ok(WaitOutcome::Exited) | Err(PtraceError::ProcessExited) => {
                        tracked.remove(&tid);
                        any_event = true;
                        continue;
                    }
                    Err(e) => {
                        runtime_err = Some(e);
                        break;
                    }
                    Ok(WaitOutcome::Stopped(status)) => {
                        any_event = true;
                        if let Some(info) = tracked.get_mut(&tid) {
                            info.stopped = true;
                        }

                        let event = (status >> 16) & 0xffff;
                        let sig = libc::WSTOPSIG(status);
                        let mut forward_sig = 0;
                        let mut use_listen = false;

                        if event == libc::PTRACE_EVENT_EXEC {
                            if let Some(info) = tracked.get_mut(&tid) {
                                info.pending_signal = 0;
                            }
                            runtime_err = Some(PtraceError::ProcessReplaced);
                            break;
                        }

                        // If a newly cloned thread stops for ANY event before we have
                        // programmed its debug registers, arm DR0..DR(n-1)/DR6/DR7 right away.
                        let needs_program = tracked.get(&tid).is_some_and(|info| !info.programmed);
                        if needs_program {
                            match program_dr(tid, &configs, dr7) {
                                Ok(()) => {
                                    if let Some(info) = tracked.get_mut(&tid) {
                                        info.programmed = true;
                                    }
                                }
                                Err(PtraceError::ProcessExited) => {
                                    tracked.remove(&tid);
                                    continue;
                                }
                                Err(e) => {
                                    runtime_err = Some(e);
                                    break;
                                }
                            }
                        }

                        if event == libc::PTRACE_EVENT_CLONE {
                            match ptrace_geteventmsg(tid) {
                                Ok(child) => {
                                    if let Ok(child_tid) = u32::try_from(child)
                                        && child_tid > 0
                                    {
                                        tracked.entry(child_tid).or_insert(TrackedTid {
                                            programmed: false,
                                            stopped: false,
                                            pending_signal: 0,
                                            group_stopped: false,
                                            stepping: false,
                                        });
                                    }
                                }
                                Err(PtraceError::ProcessExited) => {
                                    tracked.remove(&tid);
                                    continue;
                                }
                                Err(e) => {
                                    runtime_err = Some(e);
                                    break;
                                }
                            }
                        } else if event == libc::PTRACE_EVENT_STOP {
                            if is_group_stop_signal(sig) {
                                // Preserve external job-control group-stops via `PTRACE_LISTEN`
                                // instead of prematurely waking the thread with `PTRACE_CONT`.
                                use_listen = true;
                                forward_sig = sig;
                            }
                        } else if event == 0 && sig == libc::SIGTRAP {
                            match ptrace_get_debugreg(tid, 6) {
                                Ok(dr6) if (dr6 & active_mask) != 0 => match ptrace_getregs(tid) {
                                    Ok(mut regs) => {
                                        let mut needs_rf = false;
                                        for (slot, cfg) in configs.iter().enumerate() {
                                            if (dr6 & (1u64 << slot)) != 0 {
                                                collector.record(
                                                    slot as u8,
                                                    cfg.max_unique_rips,
                                                    tid,
                                                    &regs,
                                                );
                                                if cfg.kind == WatchKind::Execute {
                                                    needs_rf = true;
                                                }
                                            }
                                        }
                                        if let Err(e) = ptrace_set_debugreg(tid, 6, 0)
                                            && !matches!(e, PtraceError::ProcessExited)
                                        {
                                            runtime_err = Some(e);
                                            break;
                                        }
                                        if needs_rf {
                                            regs.eflags |= EFLAGS_RF;
                                            if let Err(e) = ptrace_setregs(tid, &regs)
                                                && !matches!(e, PtraceError::ProcessExited)
                                            {
                                                runtime_err = Some(e);
                                                break;
                                            }
                                        }
                                        forward_sig = 0;
                                    }
                                    Err(PtraceError::ProcessExited) => {
                                        tracked.remove(&tid);
                                        continue;
                                    }
                                    Err(e) => {
                                        runtime_err = Some(e);
                                        break;
                                    }
                                },
                                Ok(_) => {
                                    // Not our hardware breakpoint; forward SIGTRAP faithfully.
                                    forward_sig = libc::SIGTRAP;
                                }
                                Err(PtraceError::ProcessExited) => {
                                    tracked.remove(&tid);
                                    continue;
                                }
                                Err(e) => {
                                    runtime_err = Some(e);
                                    break;
                                }
                            }
                        } else if event == 0 {
                            // Forward all other non-ptrace signals faithfully.
                            forward_sig = sig;
                        }

                        // If stop was requested mid-handling, leave this thread stopped
                        // with its pending signal preserved for `detach_all_cleanly`.
                        if stopping() {
                            if let Some(info) = tracked.get_mut(&tid) {
                                info.pending_signal = forward_sig;
                                info.group_stopped = use_listen;
                            }
                            break;
                        }

                        let resume_res = if use_listen {
                            ptrace_listen(tid)
                        } else {
                            ptrace_cont(tid, forward_sig)
                        };
                        match resume_res {
                            Ok(()) => {
                                if let Some(info) = tracked.get_mut(&tid) {
                                    info.stopped = false;
                                    info.pending_signal = 0;
                                }
                            }
                            Err(PtraceError::ProcessExited) => {
                                tracked.remove(&tid);
                            }
                            Err(e) => {
                                runtime_err = Some(e);
                                break;
                            }
                        }
                    }
                }
            }

            if runtime_err.is_some() {
                break;
            }
            if any_event {
                idle_sleep = MIN_IDLE_POLL_SLEEP;
            } else {
                thread::sleep(idle_sleep);
                idle_sleep = (idle_sleep * 2).min(MAX_IDLE_POLL_SLEEP);
            }
        }

        let detach_res = detach_all_cleanly(&mut tracked, configs.len());

        let final_err = runtime_err.or_else(|| detach_res.err());
        collector.finish(final_err.as_ref());
        match final_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    pub(super) struct HwWatcherInner {
        state: Arc<Mutex<SharedState>>,
        stop_flag: Arc<AtomicBool>,
        thread: Option<JoinHandle<Result<(), PtraceError>>>,
        pid_guard: Option<PidGuard>,
    }

    impl HwWatcherInner {
        pub(super) fn start_multi(pid: u32, configs: &[WatchConfig]) -> Result<Self, PtraceError> {
            if pid == 0 {
                return Err(PtraceError::InvalidArgument(
                    "target pid must be non-zero".into(),
                ));
            }
            if pid == std::process::id() {
                return Err(PtraceError::InvalidArgument(
                    "cannot attach HwWatcher to self process".into(),
                ));
            }
            let dr7 = encode_dr7_slots(configs)?;
            let pid_guard = PidGuard::acquire(pid, "HwWatcher")?;

            let state = Arc::new(Mutex::new(SharedState::default()));
            let stop_flag = Arc::new(AtomicBool::new(false));
            let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), PtraceError>>(1);

            let collector = HitCollector::ByRip(Arc::clone(&state));
            let thread_stop = Arc::clone(&stop_flag);
            let owned_configs = configs.to_vec();
            let handle = thread::Builder::new()
                .name(format!("cs-ptrace-dbg-{pid}"))
                .spawn(move || {
                    debugger_loop(pid, owned_configs, dr7, collector, thread_stop, ready_tx)
                })
                .map_err(PtraceError::Io)?;

            match ready_rx.recv() {
                Ok(Ok(())) => Ok(Self {
                    state,
                    stop_flag,
                    thread: Some(handle),
                    pid_guard: Some(pid_guard),
                }),
                Ok(Err(err)) => {
                    let _ = handle.join();
                    drop(pid_guard);
                    Err(err)
                }
                Err(_) => {
                    let _ = handle.join();
                    drop(pid_guard);
                    Err(PtraceError::Io(std::io::Error::other(
                        "debugger thread terminated unexpectedly during attach",
                    )))
                }
            }
        }

        pub(super) fn hits(&self) -> WatchSnapshot {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut hits: Vec<WatchHit> = guard.hits.values().copied().collect();
            hits.sort_unstable_by(|a, b| {
                b.count
                    .cmp(&a.count)
                    .then_with(|| a.rip.cmp(&b.rip))
                    .then_with(|| a.slot.cmp(&b.slot))
            });
            WatchSnapshot {
                hits,
                total_hits: guard.total_hits,
                truncated: guard.truncated,
                active: guard.active,
                error: guard.error.clone(),
            }
        }

        pub(super) fn stop(&mut self) -> Result<(), PtraceError> {
            self.stop_flag.store(true, Ordering::Release);
            let res = if let Some(handle) = self.thread.take() {
                match handle.join() {
                    Ok(r) => r,
                    Err(_) => Err(PtraceError::Io(std::io::Error::other(
                        "debugger thread panicked",
                    ))),
                }
            } else {
                Ok(())
            };
            // Always release PID lock strictly AFTER the debugger thread has detached and joined.
            let _ = self.pid_guard.take();
            res
        }
    }

    impl Drop for HwWatcherInner {
        fn drop(&mut self) {
            let _ = self.stop();
        }
    }

    pub(super) struct AddressWatcherInner {
        state: Arc<Mutex<AddressSharedState>>,
        stop_flag: Arc<AtomicBool>,
        thread: Option<JoinHandle<Result<(), PtraceError>>>,
        pid_guard: Option<PidGuard>,
    }

    impl AddressWatcherInner {
        pub(super) fn start(
            pid: u32,
            instruction_address: u64,
            operand: MemoryOperand,
            max_unique_addresses: usize,
        ) -> Result<Self, PtraceError> {
            if pid == 0 {
                return Err(PtraceError::InvalidArgument(
                    "target pid must be non-zero".into(),
                ));
            }
            if pid == std::process::id() {
                return Err(PtraceError::InvalidArgument(
                    "cannot attach AddressWatcher to self process".into(),
                ));
            }
            operand.validate()?;
            let cfg = WatchConfig {
                address: instruction_address,
                kind: WatchKind::Execute,
                size: WatchSize::Byte1,
                max_unique_rips: 1,
            };
            let configs = vec![cfg];
            let dr7 = encode_dr7_slots(&configs)?;
            let pid_guard = PidGuard::acquire(pid, "AddressWatcher")?;

            let state = Arc::new(Mutex::new(AddressSharedState::default()));
            let stop_flag = Arc::new(AtomicBool::new(false));
            let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), PtraceError>>(1);

            let collector = HitCollector::ByAddress {
                operand,
                max_unique_addresses,
                state: Arc::clone(&state),
            };
            let thread_stop = Arc::clone(&stop_flag);
            let handle = thread::Builder::new()
                .name(format!("cs-ptrace-addr-{pid}"))
                .spawn(move || debugger_loop(pid, configs, dr7, collector, thread_stop, ready_tx))
                .map_err(PtraceError::Io)?;

            match ready_rx.recv() {
                Ok(Ok(())) => Ok(Self {
                    state,
                    stop_flag,
                    thread: Some(handle),
                    pid_guard: Some(pid_guard),
                }),
                Ok(Err(err)) => {
                    let _ = handle.join();
                    drop(pid_guard);
                    Err(err)
                }
                Err(_) => {
                    let _ = handle.join();
                    drop(pid_guard);
                    Err(PtraceError::Io(std::io::Error::other(
                        "debugger thread terminated unexpectedly during attach",
                    )))
                }
            }
        }

        pub(super) fn hits(&self) -> AddressSnapshot {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut hits: Vec<AddressHit> = guard.hits.values().copied().collect();
            hits.sort_unstable_by(|a, b| {
                b.count
                    .cmp(&a.count)
                    .then_with(|| a.address.cmp(&b.address))
            });
            AddressSnapshot {
                hits,
                total_hits: guard.total_hits,
                truncated: guard.truncated,
                active: guard.active,
                error: guard.error.clone(),
            }
        }

        pub(super) fn stop(&mut self) -> Result<(), PtraceError> {
            self.stop_flag.store(true, Ordering::Release);
            let res = if let Some(handle) = self.thread.take() {
                match handle.join() {
                    Ok(r) => r,
                    Err(_) => Err(PtraceError::Io(std::io::Error::other(
                        "debugger thread panicked",
                    ))),
                }
            } else {
                Ok(())
            };
            let _ = self.pid_guard.take();
            res
        }
    }

    impl Drop for AddressWatcherInner {
        fn drop(&mut self) {
            let _ = self.stop();
        }
    }
}

/// Active hardware breakpoint / watchpoint session attached to a target process.
pub struct HwWatcher {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    inner: imp::HwWatcherInner,
}

impl HwWatcher {
    /// Attaches to all threads of `pid`, arms hardware debug register `DR0`
    /// with `config`, and tracks newly cloned threads via `PTRACE_O_TRACECLONE`.
    pub fn start(pid: u32, config: WatchConfig) -> Result<Self, PtraceError> {
        Self::start_multi(pid, &[config])
    }

    /// Attaches to all threads of `pid`, arms `1..=4` hardware debug registers
    /// (`DR0`–`DR3`) with `configs`, and tracks newly cloned threads via
    /// `PTRACE_O_TRACECLONE`.
    pub fn start_multi(pid: u32, configs: &[WatchConfig]) -> Result<Self, PtraceError> {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            Ok(Self {
                inner: imp::HwWatcherInner::start_multi(pid, configs)?,
            })
        }
        #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
        {
            let _ = (pid, configs);
            Err(PtraceError::Unsupported(
                "HwWatcher is only supported on Linux x86_64".into(),
            ))
        }
    }

    /// Returns a snapshot of aggregated breakpoint hits and watcher status.
    pub fn hits(&self) -> WatchSnapshot {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            self.inner.hits()
        }
        #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
        {
            WatchSnapshot {
                hits: Vec::new(),
                total_hits: 0,
                truncated: false,
                active: false,
                error: Some("unsupported platform".into()),
            }
        }
    }

    /// Stops the debugger thread, clears `DR0`/`DR6`/`DR7` on every tracked
    /// thread, detaches cleanly, and releases the PID lock.
    ///
    /// Note: Linux `PTRACE_DETACH` requires a ptrace-stopped tracee, so if any
    /// thread remains stuck in uninterruptible sleep (`D`-state) past the
    /// teardown timeout (3 s), the kernel cannot detach it until it leaves
    /// `D`-state and this method returns [`PtraceError::Timeout`].
    pub fn stop(&mut self) -> Result<(), PtraceError> {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            self.inner.stop()
        }
        #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
        {
            Ok(())
        }
    }
}

/// Active execute-breakpoint watcher that records every unique effective memory
/// address accessed by a single instruction ("Find out what addresses this
/// instruction accesses").
pub struct AddressWatcher {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    inner: imp::AddressWatcherInner,
}

impl AddressWatcher {
    /// Attaches to all threads of `pid`, arms an execute hardware breakpoint on
    /// `instruction_address`, and aggregates unique memory addresses evaluated
    /// from `operand` on every hit.
    pub fn start(
        pid: u32,
        instruction_address: u64,
        operand: MemoryOperand,
        max_unique_addresses: usize,
    ) -> Result<Self, PtraceError> {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            Ok(Self {
                inner: imp::AddressWatcherInner::start(
                    pid,
                    instruction_address,
                    operand,
                    max_unique_addresses,
                )?,
            })
        }
        #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
        {
            let _ = (pid, instruction_address, operand, max_unique_addresses);
            Err(PtraceError::Unsupported(
                "AddressWatcher is only supported on Linux x86_64".into(),
            ))
        }
    }

    /// Returns a point-in-time snapshot of all unique accessed addresses.
    pub fn hits(&self) -> AddressSnapshot {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            self.inner.hits()
        }
        #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
        {
            AddressSnapshot {
                hits: Vec::new(),
                total_hits: 0,
                truncated: false,
                active: false,
                error: Some("unsupported platform".into()),
            }
        }
    }

    /// Stops the debugger thread, clears `DR0`/`DR6`/`DR7` on every tracked
    /// thread, detaches cleanly, and releases the PID lock.
    pub fn stop(&mut self) -> Result<(), PtraceError> {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            self.inner.stop()
        }
        #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
        {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dr7_encoding_matches_intel_sdm() {
        // Slot 0: Execute, 1 byte -> L0=1, R/W0=00, LEN0=00 => 0x0000_0001
        assert_eq!(
            encode_dr7(0, WatchKind::Execute, WatchSize::Byte1).unwrap(),
            0x0000_0001
        );
        // Slot 0: Write, 4 bytes -> L0=1, R/W0=01, LEN0=11 => 0x000D_0001
        assert_eq!(
            encode_dr7(0, WatchKind::Write, WatchSize::Byte4).unwrap(),
            0x000D_0001
        );
        // Slot 0: ReadWrite, 4 bytes -> L0=1, R/W0=11, LEN0=11 => 0x000F_0001
        assert_eq!(
            encode_dr7(0, WatchKind::ReadWrite, WatchSize::Byte4).unwrap(),
            0x000F_0001
        );
        // Slot 0: Write, 8 bytes -> L0=1, R/W0=01, LEN0=10 => 0x0009_0001
        assert_eq!(
            encode_dr7(0, WatchKind::Write, WatchSize::Byte8).unwrap(),
            0x0009_0001
        );
        // Slot 0: ReadWrite, 8 bytes -> L0=1, R/W0=11, LEN0=10 => 0x000B_0001
        assert_eq!(
            encode_dr7(0, WatchKind::ReadWrite, WatchSize::Byte8).unwrap(),
            0x000B_0001
        );
        // Slot 0: Write, 2 bytes -> L0=1, R/W0=01, LEN0=01 => 0x0005_0001
        assert_eq!(
            encode_dr7(0, WatchKind::Write, WatchSize::Byte2).unwrap(),
            0x0005_0001
        );
        // Slot 2: ReadWrite, 8 bytes -> L2=(1<<4), R/W2=(3<<24), LEN2=(2<<26)
        assert_eq!(
            encode_dr7(2, WatchKind::ReadWrite, WatchSize::Byte8).unwrap(),
            (1u64 << 4) | (0b11u64 << 24) | (0b10u64 << 26)
        );
        // Invalid slot & execute with size != 1.
        assert!(matches!(
            encode_dr7(4, WatchKind::Write, WatchSize::Byte4),
            Err(PtraceError::InvalidArgument(_))
        ));
        assert!(matches!(
            encode_dr7(0, WatchKind::Execute, WatchSize::Byte4),
            Err(PtraceError::InvalidArgument(_))
        ));
    }

    #[test]
    fn encode_dr7_slots_supports_one_to_four_and_rejects_invalid() {
        let c0 = WatchConfig {
            address: 0x1000,
            kind: WatchKind::Write,
            size: WatchSize::Byte4,
            max_unique_rips: 16,
        };
        let c1 = WatchConfig {
            address: 0x1008,
            kind: WatchKind::ReadWrite,
            size: WatchSize::Byte8,
            max_unique_rips: 16,
        };
        let c2 = WatchConfig {
            address: 0x40_1235,
            kind: WatchKind::Execute,
            size: WatchSize::Byte1,
            max_unique_rips: 16,
        };
        let c3 = WatchConfig {
            address: 0x2002,
            kind: WatchKind::Write,
            size: WatchSize::Byte2,
            max_unique_rips: 16,
        };
        let c4 = WatchConfig {
            address: 0x3000,
            kind: WatchKind::Write,
            size: WatchSize::Byte4,
            max_unique_rips: 16,
        };

        // Empty and >4 slots must fail with InvalidArgument.
        assert!(matches!(
            encode_dr7_slots(&[]),
            Err(PtraceError::InvalidArgument(_))
        ));
        assert!(matches!(
            encode_dr7_slots(&[c0, c1, c2, c3, c4]),
            Err(PtraceError::InvalidArgument(_))
        ));

        // Duplicate (address, kind, size) must fail.
        assert!(matches!(
            encode_dr7_slots(&[c0, c0]),
            Err(PtraceError::InvalidArgument(_))
        ));

        // Invalid config inside slice must fail (e.g. Execute with Byte4 or misaligned).
        let bad_align = WatchConfig {
            address: 0x1002,
            kind: WatchKind::Write,
            size: WatchSize::Byte4,
            max_unique_rips: 16,
        };
        assert!(matches!(
            encode_dr7_slots(&[c0, bad_align]),
            Err(PtraceError::InvalidArgument(_))
        ));

        // 1..=4 slots combine cleanly with zero bit overlap.
        let individual = [
            encode_dr7(0, c0.kind, c0.size).unwrap(),
            encode_dr7(1, c1.kind, c1.size).unwrap(),
            encode_dr7(2, c2.kind, c2.size).unwrap(),
            encode_dr7(3, c3.kind, c3.size).unwrap(),
        ];
        for i in 0..4 {
            for j in (i + 1)..4 {
                assert_eq!(
                    individual[i] & individual[j],
                    0,
                    "slot {i} and slot {j} DR7 bits must not overlap"
                );
            }
        }
        assert_eq!(encode_dr7_slots(&[c0]).unwrap(), individual[0]);
        assert_eq!(
            encode_dr7_slots(&[c0, c1]).unwrap(),
            individual[0] | individual[1]
        );
        assert_eq!(
            encode_dr7_slots(&[c0, c1, c2]).unwrap(),
            individual[0] | individual[1] | individual[2]
        );
        assert_eq!(
            encode_dr7_slots(&[c0, c1, c2, c3]).unwrap(),
            individual[0] | individual[1] | individual[2] | individual[3]
        );
    }

    #[test]
    fn watch_config_alignment_and_execute_rules() {
        let ok_exec = WatchConfig {
            address: 0x40_1235, // Execute 1-byte needs only 1-byte alignment.
            kind: WatchKind::Execute,
            size: WatchSize::Byte1,
            max_unique_rips: 64,
        };
        assert!(ok_exec.validate().is_ok());

        let bad_exec_size = WatchConfig {
            address: 0x40_1238,
            kind: WatchKind::Execute,
            size: WatchSize::Byte4,
            max_unique_rips: 64,
        };
        assert!(matches!(
            bad_exec_size.validate(),
            Err(PtraceError::InvalidArgument(_))
        ));

        let bad_zero = WatchConfig {
            address: 0,
            kind: WatchKind::Write,
            size: WatchSize::Byte4,
            max_unique_rips: 64,
        };
        assert!(matches!(
            bad_zero.validate(),
            Err(PtraceError::InvalidArgument(_))
        ));

        let bad_align_4 = WatchConfig {
            address: 0x1002,
            kind: WatchKind::Write,
            size: WatchSize::Byte4,
            max_unique_rips: 64,
        };
        assert!(matches!(
            bad_align_4.validate(),
            Err(PtraceError::InvalidArgument(_))
        ));

        let bad_align_8 = WatchConfig {
            address: 0x1004,
            kind: WatchKind::ReadWrite,
            size: WatchSize::Byte8,
            max_unique_rips: 64,
        };
        assert!(matches!(
            bad_align_8.validate(),
            Err(PtraceError::InvalidArgument(_))
        ));

        let ok_align_8 = WatchConfig {
            address: 0x1008,
            kind: WatchKind::ReadWrite,
            size: WatchSize::Byte8,
            max_unique_rips: 64,
        };
        assert!(ok_align_8.validate().is_ok());
    }

    #[test]
    fn memory_operand_evaluate_handles_sib_32bit_ip_rel_and_segments() {
        let regs = Registers {
            rip: 0x0001_4000_1000,
            rax: 0x0000_0003,
            rbx: 0x7FFF_0000_1000,
            rcx: 0x0000_0001_2000_0010,
            ..Registers::default()
        };

        // 64-bit [rbx + rax*4 + 0x18]
        let op64 = MemoryOperand {
            base: Some(GpReg::Rbx),
            index: Some(GpReg::Rax),
            scale: 4,
            displacement: 0x18,
            segment: SegmentReg::None,
            address_size: 64,
            ip_relative: false,
            instruction_len: 5,
        };
        assert!(op64.validate().is_ok());
        assert_eq!(
            op64.evaluate(&regs, 0, 0),
            (0x7FFF_0000_1000 + 3 * 4 + 0x18, Some(0x7FFF_0000_1000))
        );

        // 32-bit [ecx - 0x20] wraps within 32 bits and masks upper bits of rcx.
        let op32 = MemoryOperand {
            base: Some(GpReg::Ecx),
            index: None,
            scale: 1,
            displacement: -0x20,
            segment: SegmentReg::None,
            address_size: 32,
            ip_relative: false,
            instruction_len: 3,
        };
        assert_eq!(op32.evaluate(&regs, 0, 0), (0x1FFF_FFF0, Some(0x2000_0010)));

        // RIP-relative [rip + 0x200] with 7-byte instruction.
        let op_rip = MemoryOperand {
            base: None,
            index: None,
            scale: 1,
            displacement: 0x200,
            segment: SegmentReg::None,
            address_size: 64,
            ip_relative: true,
            instruction_len: 7,
        };
        assert_eq!(op_rip.evaluate(&regs, 0, 0), (0x0001_4000_1207, None));

        // Segment override gs:[0x30]
        let op_gs = MemoryOperand {
            base: None,
            index: None,
            scale: 1,
            displacement: 0x30,
            segment: SegmentReg::Gs,
            address_size: 64,
            ip_relative: false,
            instruction_len: 9,
        };
        assert_eq!(
            op_gs.evaluate(&regs, 0x1000, 0x7F00_0000),
            (0x7F00_0030, None)
        );

        // Invalid scale / address size rejected.
        let bad_scale = MemoryOperand { scale: 3, ..op64 };
        assert!(matches!(
            bad_scale.validate(),
            Err(PtraceError::InvalidArgument(_))
        ));
        let bad_width = MemoryOperand {
            address_size: 24,
            ..op64
        };
        assert!(matches!(
            bad_width.validate(),
            Err(PtraceError::InvalidArgument(_))
        ));
    }
}
