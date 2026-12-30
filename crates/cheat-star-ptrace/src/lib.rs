//! Isolated Linux `ptrace` backend for Cheat Star.
//!
//! All `unsafe` FFI calls into `libc` are confined to this crate so the main
//! `cheat-star` crate keeps `#![forbid(unsafe_code)]` intact. No raw `libc`
//! types are exposed in the public API.

#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

pub mod debug;
pub mod error;
pub mod lock;
pub mod remote;
pub mod stepper;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod exit;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod sys;

pub use debug::{
    AddressHit, AddressSnapshot, AddressWatcher, GpReg, HwWatcher, MemoryOperand, Registers,
    SegmentReg, WatchConfig, WatchHit, WatchKind, WatchSize, WatchSnapshot, encode_dr7,
    encode_dr7_slots,
};
pub use error::PtraceError;
pub use lock::PidGuard;
pub use remote::{
    CodePatch, MemProt, THREAD_RUNNING, THREAD_STARTED, find_nearby_map_gaps,
    find_nearby_map_gaps_bounded, guarded_code_patch, is_wine_exe_name, is_wine_process,
    remote_mmap, remote_mmap32, remote_mprotect, remote_munmap, remote_start_thread,
};
pub use stepper::{
    DebugCommand, DebugRegister, DebugSnapshot, DebugThread, Debugger, MAX_BREAKPOINTS, StopReason,
};
