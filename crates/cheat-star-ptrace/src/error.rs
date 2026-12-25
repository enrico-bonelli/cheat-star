//! Safe error types for Linux `ptrace` operations.

use std::fmt;

/// Errors returned by `cheat-star-ptrace` operations.
#[derive(Debug)]
pub enum PtraceError {
    /// The caller lacks permission to trace the target (e.g., Yama `ptrace_scope`
    /// or `EPERM`/`EACCES`).
    PermissionDenied,
    /// The target process or thread has exited (`ESRCH`).
    ProcessExited,
    /// The target process replaced its address space via `execve(2)`.
    ProcessReplaced,
    /// The target process is busy (already locked in-process, already traced,
    /// or a thread's `RIP` lies inside a guarded/unmapped range).
    Busy(String),
    /// The operation is not supported on this platform, kernel, or target
    /// runtime (e.g., non-x86_64, missing Linux 6.4+ SUD support, or 32-bit WoW64).
    Unsupported(String),
    /// A bounded wait for a tracee stop timed out.
    Timeout,
    /// Observed bytes at the patch site did not match the expected pre-image.
    StaleBytes,
    /// Caller supplied an invalid argument (alignment, size bounds, zero PID, etc.).
    InvalidArgument(String),
    /// A multi-word write failed partway through; rollback was attempted before returning.
    PartialWrite {
        address: u64,
        written: usize,
        total: usize,
        reason: String,
    },
    /// Any other OS / I/O error.
    Io(std::io::Error),
}

impl fmt::Display for PtraceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PermissionDenied => {
                write!(f, "permission denied attaching ptrace to target process")
            }
            Self::ProcessExited => write!(f, "target process or thread exited"),
            Self::ProcessReplaced => write!(f, "target process executed a new image (execve)"),
            Self::Busy(msg) => write!(f, "target process is busy: {msg}"),
            Self::Unsupported(msg) => write!(f, "unsupported operation: {msg}"),
            Self::Timeout => write!(f, "timed out waiting for target thread to stop"),
            Self::StaleBytes => write!(f, "target memory bytes did not match expected bytes"),
            Self::InvalidArgument(msg) => write!(f, "invalid argument: {msg}"),
            Self::PartialWrite {
                address,
                written,
                total,
                reason,
            } => write!(
                f,
                "partial write at {address:#x} ({written}/{total} bytes): {reason}"
            ),
            Self::Io(err) => write!(f, "ptrace I/O error: {err}"),
        }
    }
}

impl std::error::Error for PtraceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for PtraceError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

#[cfg(target_os = "linux")]
impl PtraceError {
    /// Maps a raw Linux `errno` code into a structured [`PtraceError`].
    pub(crate) fn from_errno(errno: i32) -> Self {
        match errno {
            libc::EPERM | libc::EACCES => Self::PermissionDenied,
            libc::ESRCH => Self::ProcessExited,
            libc::EBUSY => Self::Busy("target process is busy or already traced".into()),
            libc::ETIMEDOUT => Self::Timeout,
            libc::ESTALE => Self::StaleBytes,
            libc::ENOTSUP | libc::ENOSYS => {
                Self::Unsupported(std::io::Error::from_raw_os_error(errno).to_string())
            }
            libc::EINVAL => {
                Self::InvalidArgument(std::io::Error::from_raw_os_error(errno).to_string())
            }
            _ => Self::Io(std::io::Error::from_raw_os_error(errno)),
        }
    }

    /// Maps an `io::Error` encountered while reading `/proc/<pid>/...`.
    pub(crate) fn from_proc_io(err: std::io::Error) -> Self {
        match err.kind() {
            std::io::ErrorKind::NotFound => Self::ProcessExited,
            std::io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            _ => match err.raw_os_error() {
                Some(libc::ESRCH) => Self::ProcessExited,
                Some(libc::EPERM | libc::EACCES) => Self::PermissionDenied,
                _ => Self::Io(err),
            },
        }
    }
}
