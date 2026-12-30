//! Minimal, tightly audited `unsafe` wrappers over Linux `x86_64` `ptrace`
//! and `waitpid` syscalls.
//!
//! Every `unsafe` block in this module documents its exact preconditions and
//! memory-safety invariants. Higher-level RAII teardown guarantees live in
//! `remote.rs` and `debug.rs`.

use std::ffi::c_void;
use std::mem::{MaybeUninit, offset_of, size_of};
use std::thread;
use std::time::{Duration, Instant};

use crate::error::PtraceError;

/// Linux 6.4+ checkpoint/restore ABI for Syscall User Dispatch (SUD).
pub(crate) const PTRACE_SET_SUD: libc::c_uint = 0x4210;
pub(crate) const PTRACE_GET_SUD: libc::c_uint = 0x4211;

/// Kernel `struct ptrace_sud_config` layout (Linux 6.4+).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SudConfig {
    pub mode: u64,
    pub selector: u64,
    pub offset: u64,
    pub len: u64,
}

/// Outcome of a single non-blocking `waitpid(tid, ..., __WALL | WNOHANG)` poll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WaitOutcome {
    /// No state change ready for `tid`.
    StillRunning,
    /// `tid` stopped with raw wait status.
    Stopped(libc::c_int),
    /// `tid` exited or was terminated by a signal.
    Exited,
}

/// Returns the current thread's OS `errno`.
pub(crate) fn last_errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Resets the current thread's `errno` to 0 (required before `PTRACE_PEEK*`).
fn clear_errno() {
    // SAFETY: `libc::__errno_location()` always returns a valid, aligned,
    // thread-local pointer to the current thread's `errno` storage on Linux.
    unsafe {
        *libc::__errno_location() = 0;
    }
}

/// Returns the system page size in bytes (always a power of two >= 4096).
pub(crate) fn page_size() -> Result<u64, PtraceError> {
    // SAFETY: `sysconf(_SC_PAGESIZE)` has no memory preconditions and simply
    // queries the kernel/libc constant page size.
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if size <= 0 {
        return Err(PtraceError::from_errno(last_errno()));
    }
    let size = size as u64;
    if !size.is_power_of_two() {
        return Err(PtraceError::Unsupported(format!(
            "unexpected non-power-of-two page size: {size}"
        )));
    }
    Ok(size)
}

/// Converts a `u32` Linux PID/TID into `libc::pid_t`, rejecting values outside `i32`.
pub(crate) fn to_pid_t(id: u32) -> Result<libc::pid_t, PtraceError> {
    libc::pid_t::try_from(id)
        .ok()
        .filter(|&p| p > 0)
        .ok_or_else(|| PtraceError::InvalidArgument(format!("invalid pid/tid: {id}")))
}

/// Attaches to `tid` via `PTRACE_SEIZE` without stopping it or sending `SIGSTOP`.
pub(crate) fn ptrace_seize(tid: u32, options: libc::c_ulong) -> Result<(), PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    // SAFETY: `PTRACE_SEIZE` takes `(request, pid, addr=0, data=options)` where
    // `addr` is unused and `data` is a bitmask of `PTRACE_O_*` options passed
    // by value. No pointers are dereferenced by the kernel. Callers must track
    // the seized `tid` in an RAII guard or teardown list to ensure `PTRACE_DETACH`.
    let rc = unsafe {
        libc::ptrace(
            libc::PTRACE_SEIZE,
            raw_tid,
            std::ptr::null_mut::<c_void>(),
            options as *mut c_void,
        )
    };
    if rc == -1 {
        Err(PtraceError::from_errno(last_errno()))
    } else {
        Ok(())
    }
}

/// Sets ptrace options (`PTRACE_O_*`) on a stopped tracee via `PTRACE_SETOPTIONS`.
pub(crate) fn ptrace_setoptions(tid: u32, options: libc::c_ulong) -> Result<(), PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    // SAFETY: `PTRACE_SETOPTIONS` takes `addr=0` and `data=options` by value
    // (bitmask of `PTRACE_O_*` flags). No pointers are dereferenced by the kernel.
    let rc = unsafe {
        libc::ptrace(
            libc::PTRACE_SETOPTIONS,
            raw_tid,
            std::ptr::null_mut::<c_void>(),
            options as *mut c_void,
        )
    };
    if rc == -1 {
        Err(PtraceError::from_errno(last_errno()))
    } else {
        Ok(())
    }
}

/// Requests an already-seized tracee to enter ptrace-stop (`PTRACE_EVENT_STOP`).
pub(crate) fn ptrace_interrupt(tid: u32) -> Result<(), PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    // SAFETY: `PTRACE_INTERRUPT` takes no pointer arguments (`addr=0, data=0`)
    // and only operates on a tracee previously attached with `PTRACE_SEIZE`.
    let rc = unsafe {
        libc::ptrace(
            libc::PTRACE_INTERRUPT,
            raw_tid,
            std::ptr::null_mut::<c_void>(),
            std::ptr::null_mut::<c_void>(),
        )
    };
    if rc == -1 {
        Err(PtraceError::from_errno(last_errno()))
    } else {
        Ok(())
    }
}

/// Resumes a stopped tracee, optionally delivering `signal` (0 = no signal).
pub(crate) fn ptrace_cont(tid: u32, signal: libc::c_int) -> Result<(), PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    // SAFETY: `PTRACE_CONT` takes `addr=0` and `data=signal` by value (integer
    // cast to pointer as specified by Linux `ptrace(2)`). No pointers are read.
    let rc = unsafe {
        libc::ptrace(
            libc::PTRACE_CONT,
            raw_tid,
            std::ptr::null_mut::<c_void>(),
            signal as usize as *mut c_void,
        )
    };
    if rc == -1 {
        Err(PtraceError::from_errno(last_errno()))
    } else {
        Ok(())
    }
}

/// Lets a stopped tracee run one instruction, optionally delivering `signal`.
pub(crate) fn ptrace_singlestep(tid: u32, signal: libc::c_int) -> Result<(), PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    // SAFETY: `PTRACE_SINGLESTEP` takes `addr=0` and `data=signal` by value,
    // like `PTRACE_CONT`. No pointers are read.
    let rc = unsafe {
        libc::ptrace(
            libc::PTRACE_SINGLESTEP,
            raw_tid,
            std::ptr::null_mut::<c_void>(),
            signal as usize as *mut c_void,
        )
    };
    if rc == -1 {
        Err(PtraceError::from_errno(last_errno()))
    } else {
        Ok(())
    }
}

/// Resumes a tracee stopped in a job-control group-stop (`PTRACE_EVENT_STOP`
/// with `SIGSTOP`/`SIGTSTP`/`SIGTTIN`/`SIGTTOU`) into `PTRACE_LISTEN` state so
/// it remains stopped until an external `SIGCONT` (or `PTRACE_INTERRUPT`) arrives.
pub(crate) fn ptrace_listen(tid: u32) -> Result<(), PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    // SAFETY: `PTRACE_LISTEN` takes no pointer arguments (`addr=0, data=0`)
    // and only operates on a tracee previously attached with `PTRACE_SEIZE`
    // that is currently in a `PTRACE_EVENT_STOP` group-stop.
    let rc = unsafe {
        libc::ptrace(
            libc::PTRACE_LISTEN,
            raw_tid,
            std::ptr::null_mut::<c_void>(),
            std::ptr::null_mut::<c_void>(),
        )
    };
    if rc == -1 {
        Err(PtraceError::from_errno(last_errno()))
    } else {
        Ok(())
    }
}

/// Detaches from a stopped tracee, optionally delivering `signal` (0 = no signal).
pub(crate) fn ptrace_detach(tid: u32, signal: libc::c_int) -> Result<(), PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    // SAFETY: `PTRACE_DETACH` takes `addr=0` and `data=signal` by value. Called
    // during RAII teardown after the tracee is stopped so it resumes cleanly.
    let rc = unsafe {
        libc::ptrace(
            libc::PTRACE_DETACH,
            raw_tid,
            std::ptr::null_mut::<c_void>(),
            signal as usize as *mut c_void,
        )
    };
    if rc == -1 {
        Err(PtraceError::from_errno(last_errno()))
    } else {
        Ok(())
    }
}

/// Reads the general-purpose register set of a stopped `x86_64` tracee.
pub(crate) fn ptrace_getregs(tid: u32) -> Result<libc::user_regs_struct, PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    let mut regs = MaybeUninit::<libc::user_regs_struct>::uninit();
    // SAFETY: `regs.as_mut_ptr()` points to valid, properly aligned writable
    // storage of size `sizeof(user_regs_struct)`. On `rc == 0`, the kernel has
    // initialized the entire struct before returning.
    let rc = unsafe {
        libc::ptrace(
            libc::PTRACE_GETREGS,
            raw_tid,
            std::ptr::null_mut::<c_void>(),
            regs.as_mut_ptr(),
        )
    };
    if rc == -1 {
        Err(PtraceError::from_errno(last_errno()))
    } else {
        // SAFETY: `PTRACE_GETREGS` returned 0, guaranteeing `regs` is initialized.
        Ok(unsafe { regs.assume_init() })
    }
}

/// Writes the general-purpose register set of a stopped `x86_64` tracee.
pub(crate) fn ptrace_setregs(tid: u32, regs: &libc::user_regs_struct) -> Result<(), PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    // SAFETY: `regs` is a valid, initialized reference to `user_regs_struct`,
    // which the kernel only reads during `PTRACE_SETREGS`.
    let rc = unsafe {
        libc::ptrace(
            libc::PTRACE_SETREGS,
            raw_tid,
            std::ptr::null_mut::<c_void>(),
            regs as *const libc::user_regs_struct as *mut c_void,
        )
    };
    if rc == -1 {
        Err(PtraceError::from_errno(last_errno()))
    } else {
        Ok(())
    }
}

/// Reads an 8-byte word from the tracee's text segment (`PTRACE_PEEKTEXT`).
pub(crate) fn ptrace_peektext(tid: u32, address: u64) -> Result<u64, PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    clear_errno();
    // SAFETY: `PTRACE_PEEKTEXT` interprets `addr` as a remote address in the
    // tracee's address space (never dereferenced in the tracer). `errno` was
    // cleared immediately prior so `-1` is unambiguously distinguished from error.
    let word = unsafe {
        libc::ptrace(
            libc::PTRACE_PEEKTEXT,
            raw_tid,
            address as usize as *mut c_void,
            std::ptr::null_mut::<c_void>(),
        )
    };
    let err = last_errno();
    if word == -1 && err != 0 {
        Err(PtraceError::from_errno(err))
    } else {
        Ok(word as u64)
    }
}

/// Writes an 8-byte word to the tracee's text segment (`PTRACE_POKETEXT`).
pub(crate) fn ptrace_poketext(tid: u32, address: u64, word: u64) -> Result<(), PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    // SAFETY: `PTRACE_POKETEXT` takes a remote tracee address and an 8-byte word
    // by value; no tracer memory is dereferenced. Callers restore original text
    // via RAII teardown guards.
    let rc = unsafe {
        libc::ptrace(
            libc::PTRACE_POKETEXT,
            raw_tid,
            address as usize as *mut c_void,
            word as usize as *mut c_void,
        )
    };
    if rc == -1 {
        Err(PtraceError::from_errno(last_errno()))
    } else {
        Ok(())
    }
}

/// Reads an 8-byte word from the tracee's data segment (`PTRACE_PEEKDATA`).
pub(crate) fn ptrace_peekdata(tid: u32, address: u64) -> Result<u64, PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    clear_errno();
    // SAFETY: `PTRACE_PEEKDATA` takes a remote tracee address by value; `errno`
    // was cleared immediately prior to disambiguate `-1` data from an error.
    let word = unsafe {
        libc::ptrace(
            libc::PTRACE_PEEKDATA,
            raw_tid,
            address as usize as *mut c_void,
            std::ptr::null_mut::<c_void>(),
        )
    };
    let err = last_errno();
    if word == -1 && err != 0 {
        Err(PtraceError::from_errno(err))
    } else {
        Ok(word as u64)
    }
}

/// Writes an 8-byte word to the tracee's data segment (`PTRACE_POKEDATA`).
pub(crate) fn ptrace_pokedata(tid: u32, address: u64, word: u64) -> Result<(), PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    // SAFETY: `PTRACE_POKEDATA` takes a remote tracee address and an 8-byte word
    // by value; no tracer memory is dereferenced.
    let rc = unsafe {
        libc::ptrace(
            libc::PTRACE_POKEDATA,
            raw_tid,
            address as usize as *mut c_void,
            word as usize as *mut c_void,
        )
    };
    if rc == -1 {
        Err(PtraceError::from_errno(last_errno()))
    } else {
        Ok(())
    }
}

/// Computes the byte offset of `u_debugreg[reg]` inside `libc::user` using
/// `std::mem::offset_of!` (no hardcoded magic offsets).
pub(crate) fn debugreg_offset(reg: usize) -> Result<usize, PtraceError> {
    if reg >= 8 {
        return Err(PtraceError::InvalidArgument(format!(
            "debug register index out of range: {reg}"
        )));
    }
    let base = offset_of!(libc::user, u_debugreg);
    Ok(base + reg * size_of::<libc::c_ulonglong>())
}

/// Reads debug register `DR<reg>` (0..=7) of a stopped tracee via `PTRACE_PEEKUSER`.
pub(crate) fn ptrace_get_debugreg(tid: u32, reg: usize) -> Result<u64, PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    let offset = debugreg_offset(reg)?;
    clear_errno();
    // SAFETY: `offset` is computed via `offset_of!(libc::user, u_debugreg)` plus
    // a bounds-checked element index `< 8`. `errno` was cleared immediately prior.
    let val = unsafe {
        libc::ptrace(
            libc::PTRACE_PEEKUSER,
            raw_tid,
            offset as *mut c_void,
            std::ptr::null_mut::<c_void>(),
        )
    };
    let err = last_errno();
    if val == -1 && err != 0 {
        Err(PtraceError::from_errno(err))
    } else {
        Ok(val as u64)
    }
}

/// Writes debug register `DR<reg>` (0..=7) of a stopped tracee via `PTRACE_POKEUSER`.
pub(crate) fn ptrace_set_debugreg(tid: u32, reg: usize, value: u64) -> Result<(), PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    let offset = debugreg_offset(reg)?;
    // SAFETY: `offset` is computed via `offset_of!(libc::user, u_debugreg)` plus
    // a bounds-checked element index `< 8`, and `value` is passed by value.
    let rc = unsafe {
        libc::ptrace(
            libc::PTRACE_POKEUSER,
            raw_tid,
            offset as *mut c_void,
            value as usize as *mut c_void,
        )
    };
    if rc == -1 {
        Err(PtraceError::from_errno(last_errno()))
    } else {
        Ok(())
    }
}

/// Reads the `PTRACE_GETEVENTMSG` payload (e.g. cloned child TID on `PTRACE_EVENT_CLONE`).
pub(crate) fn ptrace_geteventmsg(tid: u32) -> Result<u64, PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    let mut msg: libc::c_ulong = 0;
    // SAFETY: `&mut msg` is a valid, aligned writable `c_ulong` pointer for
    // `PTRACE_GETEVENTMSG`.
    let rc = unsafe {
        libc::ptrace(
            libc::PTRACE_GETEVENTMSG,
            raw_tid,
            std::ptr::null_mut::<c_void>(),
            &mut msg as *mut libc::c_ulong as *mut c_void,
        )
    };
    if rc == -1 {
        Err(PtraceError::from_errno(last_errno()))
    } else {
        Ok(msg as u64)
    }
}

/// `si_code` of the `SIGTRAP` sent after a single step over a system call.
const TRAP_BRKPT: libc::c_int = 1;
/// `si_code` of the `SIGTRAP` sent after any other single step.
const TRAP_TRACE: libc::c_int = 2;
/// `si_code` of the `SIGTRAP` sent for a hit in `DR0`–`DR3`.
const TRAP_HWBKPT: libc::c_int = 4;

fn is_hardware_trap(info: &libc::siginfo_t) -> bool {
    info.si_signo == libc::SIGTRAP && info.si_code == TRAP_HWBKPT
}

/// Returns `true` if `tid` is stopped to receive the `SIGTRAP` of a hardware
/// breakpoint.
pub(crate) fn stopped_by_hardware_trap(tid: u32) -> Result<bool, PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    let mut info = MaybeUninit::<libc::siginfo_t>::uninit();
    // SAFETY: `info` is writable storage for the one record the kernel returns.
    let rc = unsafe {
        libc::ptrace(
            libc::PTRACE_GETSIGINFO,
            raw_tid,
            std::ptr::null_mut::<c_void>(),
            info.as_mut_ptr(),
        )
    };
    if rc == -1 {
        return match last_errno() {
            // A group-stop has no signal information.
            libc::EINVAL => Ok(false),
            errno => Err(PtraceError::from_errno(errno)),
        };
    }
    // SAFETY: the kernel initialised `info` when the call succeeded.
    Ok(is_hardware_trap(unsafe { info.assume_init_ref() }))
}

/// Returns `true` if the stopped `tid` still has the `SIGTRAP` of a hardware
/// breakpoint waiting in its own signal queue.
pub(crate) fn hardware_trap_queued(tid: u32) -> Result<bool, PtraceError> {
    signal_queued(tid, is_hardware_trap)
}

/// Like [`hardware_trap_queued`], also for the `SIGTRAP` of a single step.
pub(crate) fn step_trap_queued(tid: u32) -> Result<bool, PtraceError> {
    signal_queued(tid, |info| {
        info.si_signo == libc::SIGTRAP
            && matches!(info.si_code, TRAP_BRKPT | TRAP_TRACE | TRAP_HWBKPT)
    })
}

fn signal_queued(tid: u32, wanted: fn(&libc::siginfo_t) -> bool) -> Result<bool, PtraceError> {
    #[repr(C)]
    struct PeekArgs {
        off: u64,
        flags: u32,
        nr: i32,
    }
    const BATCH: usize = 16;
    let raw_tid = to_pid_t(tid)?;
    let mut off = 0;
    loop {
        let args = PeekArgs {
            off,
            flags: 0,
            nr: BATCH as i32,
        };
        let mut queued = [const { MaybeUninit::<libc::siginfo_t>::uninit() }; BATCH];
        // SAFETY: `args` matches `struct ptrace_peeksiginfo_args`, and `queued`
        // has room for the `nr` records that the kernel may write.
        let count = unsafe {
            libc::ptrace(
                libc::PTRACE_PEEKSIGINFO,
                raw_tid,
                &args as *const PeekArgs as *mut c_void,
                queued.as_mut_ptr() as *mut c_void,
            )
        };
        if count < 0 {
            return Err(PtraceError::from_errno(last_errno()));
        }
        let count = (count as usize).min(BATCH);
        let found = queued[..count].iter().any(|info| {
            // SAFETY: the kernel initialised the first `count` records.
            wanted(unsafe { info.assume_init_ref() })
        });
        if found || count < BATCH {
            return Ok(found);
        }
        off += count as u64;
    }
}

/// Queries Linux 6.4+ Syscall User Dispatch configuration (`PTRACE_GET_SUD`).
pub(crate) fn ptrace_get_sud(tid: u32) -> Result<SudConfig, PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    let mut sud = SudConfig::default();
    // SAFETY: `addr` passes `size_of::<SudConfig>()` and `data` points to valid,
    // aligned, initialized `#[repr(C)] SudConfig` storage matching Linux's
    // `struct ptrace_sud_config` ABI.
    let rc = unsafe {
        libc::ptrace(
            PTRACE_GET_SUD,
            raw_tid,
            size_of::<SudConfig>() as *mut c_void,
            &mut sud as *mut SudConfig as *mut c_void,
        )
    };
    if rc == -1 {
        let err = last_errno();
        if matches!(err, libc::EIO | libc::EINVAL | libc::ENOTSUP | libc::ENOSYS) {
            return Err(PtraceError::Unsupported(
                "kernel does not support PTRACE_GET_SUD (Linux 6.4+ required)".into(),
            ));
        }
        return Err(PtraceError::from_errno(err));
    }
    Ok(sud)
}

/// Sets Linux 6.4+ Syscall User Dispatch configuration (`PTRACE_SET_SUD`).
pub(crate) fn ptrace_set_sud(tid: u32, sud: &SudConfig) -> Result<(), PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    // SAFETY: `addr` passes `size_of::<SudConfig>()` and `data` points to valid,
    // initialized `#[repr(C)] SudConfig` storage read by the kernel.
    let rc = unsafe {
        libc::ptrace(
            PTRACE_SET_SUD,
            raw_tid,
            size_of::<SudConfig>() as *mut c_void,
            sud as *const SudConfig as *mut c_void,
        )
    };
    if rc == -1 {
        Err(PtraceError::from_errno(last_errno()))
    } else {
        Ok(())
    }
}

/// Single non-blocking poll of a specific `tid` via `waitpid(tid, ..., __WALL | WNOHANG)`.
/// Never calls `waitpid(-1)`.
pub(crate) fn waitpid_tid_nohang(tid: u32) -> Result<WaitOutcome, PtraceError> {
    let raw_tid = to_pid_t(tid)?;
    loop {
        let mut status: libc::c_int = 0;
        // SAFETY: `raw_tid > 0` targets a single specific thread (never `-1`)
        // and `&mut status` is valid writable `c_int` storage.
        let r = unsafe { libc::waitpid(raw_tid, &mut status, libc::__WALL | libc::WNOHANG) };
        if r == 0 {
            return Ok(WaitOutcome::StillRunning);
        }
        if r == raw_tid {
            if libc::WIFSTOPPED(status) {
                return Ok(WaitOutcome::Stopped(status));
            }
            if libc::WIFEXITED(status) || libc::WIFSIGNALED(status) {
                return Ok(WaitOutcome::Exited);
            }
            return Ok(WaitOutcome::StillRunning);
        }
        let err = last_errno();
        if err == libc::EINTR {
            continue;
        }
        if err == libc::ECHILD || err == libc::ESRCH {
            return Err(PtraceError::ProcessExited);
        }
        return Err(PtraceError::from_errno(err));
    }
}

/// Bounded wait for a specific `tid` to enter a stopped state.
pub(crate) fn await_stop(tid: u32, timeout: Duration) -> Result<libc::c_int, PtraceError> {
    let deadline = Instant::now() + timeout;
    loop {
        match waitpid_tid_nohang(tid)? {
            WaitOutcome::Stopped(status) => return Ok(status),
            WaitOutcome::Exited => return Err(PtraceError::ProcessExited),
            WaitOutcome::StillRunning => {
                if Instant::now() >= deadline {
                    return Err(PtraceError::Timeout);
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

/// Returns `true` if `sig` is a job-control group-stop signal (`SIGSTOP`,
/// `SIGTSTP`, `SIGTTIN`, or `SIGTTOU`).
pub(crate) fn is_group_stop_signal(sig: libc::c_int) -> bool {
    matches!(
        sig,
        libc::SIGSTOP | libc::SIGTSTP | libc::SIGTTIN | libc::SIGTTOU
    )
}

/// Extracts the signal to preserve/deliver on detach from a wait status.
///
/// - Normal signal-delivery stop (`event == 0`): preserve `WSTOPSIG(status)`.
/// - Pre-existing job-control group-stop (`event == PTRACE_EVENT_STOP` with
///   `SIGSTOP`, `SIGTSTP`, `SIGTTIN`, or `SIGTTOU`): preserve that signal.
/// - Ptrace-originated stops (`PTRACE_INTERRUPT`, `PTRACE_EVENT_CLONE`,
///   `PTRACE_EVENT_EXEC`, etc.): `0`.
pub(crate) fn pending_delivery_signal(status: libc::c_int) -> libc::c_int {
    let event = (status >> 16) & 0xffff;
    let sig = libc::WSTOPSIG(status);
    if event == 0 || (event == libc::PTRACE_EVENT_STOP && is_group_stop_signal(sig)) {
        sig
    } else {
        0
    }
}

const CRASH_SLOTS: usize = 32;
/// Crash handlers replaced by [`handle_crash`], indexed by signal number.
static PREVIOUS: [std::sync::OnceLock<libc::sigaction>; CRASH_SLOTS] =
    [const { std::sync::OnceLock::new() }; CRASH_SLOTS];

/// Run `callback` when the process exits normally, including after a panic on
/// the main thread.
pub(crate) fn on_exit(callback: extern "C" fn()) {
    // SAFETY: `callback` is a plain function valid for the whole process.
    unsafe {
        libc::atexit(callback);
    }
}

fn current_action(signal: i32) -> Option<libc::sigaction> {
    let mut old = MaybeUninit::<libc::sigaction>::uninit();
    // SAFETY: a null new action only queries; `old` is valid for writes.
    let result = unsafe { libc::sigaction(signal, std::ptr::null(), old.as_mut_ptr()) };
    // SAFETY: the kernel filled `old` when the call succeeded.
    (result == 0).then(|| unsafe { old.assume_init() })
}

fn install(signal: i32, handler: usize, flags: i32) {
    // SAFETY: all-zero is a valid `sigaction` (empty mask, default handler).
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = handler;
    // Stack overflows can only be handled on the alternate stack.
    action.sa_flags = libc::SA_RESTART | libc::SA_ONSTACK | flags;
    // SAFETY: `action` is initialised. Callers pass an async-signal-safe
    // function whose signature matches `flags`.
    unsafe {
        libc::sigaction(signal, &action, std::ptr::null_mut());
    }
}

/// Install `handler` unless `signal` is ignored or already handled.
pub(crate) fn handle_if_default(signal: i32, handler: extern "C" fn(i32)) {
    if current_action(signal).is_some_and(|old| old.sa_sigaction == libc::SIG_DFL) {
        install(signal, handler as *const () as usize, 0);
    }
}

/// Detach every debugger thread when `signal` reports a crash, then hand it
/// back to the previous action.
pub(crate) fn handle_crash(signal: i32) {
    if let (Some(old), Some(slot)) = (current_action(signal), PREVIOUS.get(signal as usize)) {
        let _ = slot.set(old);
        install(signal, crashed as *const () as usize, libc::SA_SIGINFO);
    }
}

extern "C" fn crashed(signal: i32, info: *const libc::siginfo_t, _context: *const c_void) {
    crate::exit::wait_disarmed();
    if let Some(old) = PREVIOUS.get(signal as usize).and_then(|slot| slot.get()) {
        // SAFETY: `old` was returned by the kernel for this signal.
        unsafe {
            libc::sigaction(signal, old, std::ptr::null_mut());
        }
    }
    // SAFETY: the kernel passes a valid `siginfo_t` to an SA_SIGINFO handler.
    let from_kernel = unsafe { (*info).si_code } > 0;
    if !from_kernel {
        // A real fault repeats on return, with its address intact for Rust's
        // stack overflow report. A sent signal has to be sent again.
        // SAFETY: `raise` is async-signal-safe and has no preconditions.
        unsafe {
            libc::raise(signal);
        }
    }
}

/// Terminate this process with the default action of `signal`.
pub(crate) fn die_by(signal: i32) {
    let mut set = MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: async-signal-safe calls. Unblocking `signal` on the calling
    // thread guarantees delivery even if every other thread blocks it.
    unsafe {
        libc::sigemptyset(set.as_mut_ptr());
        libc::sigaddset(set.as_mut_ptr(), signal);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, set.as_ptr(), std::ptr::null_mut());
        libc::signal(signal, libc::SIG_DFL);
        libc::kill(libc::getpid(), signal);
    }
}

pub(crate) fn block_signals(signals: &[i32]) {
    let mut set = MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: `sigemptyset` initialises `set` before any other use, and a null
    // old-set pointer is allowed.
    unsafe {
        libc::sigemptyset(set.as_mut_ptr());
        for &signal in signals {
            libc::sigaddset(set.as_mut_ptr(), signal);
        }
        libc::pthread_sigmask(libc::SIG_BLOCK, set.as_ptr(), std::ptr::null_mut());
    }
}

/// Async-signal-safe sleep.
pub(crate) fn signal_safe_sleep(duration: Duration) {
    let request = libc::timespec {
        tv_sec: duration.as_secs() as libc::time_t,
        tv_nsec: libc::c_long::from(duration.subsec_nanos() as i32),
    };
    // SAFETY: `request` is a valid timespec; the remainder pointer may be null.
    unsafe {
        libc::nanosleep(&request, std::ptr::null_mut());
    }
}
