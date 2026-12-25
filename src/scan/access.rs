use std::fmt;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccessError {
    Denied,
    Closed,
    Replaced,
    Missing(u64),
    Ambiguous(String),
    Cancelled,
    ReadOnly,
    Busy(String),
    Unsupported(String),
    StaleBytes,
    Timeout,
    PartialWrite {
        address: u64,
        written: usize,
        total: usize,
    },
}
impl fmt::Display for AccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Denied => write!(f, "Permission denied reading game memory"),
            Self::Closed => write!(f, "Game no longer available"),
            Self::Replaced => write!(f, "Process changed. Select the game again."),
            Self::Missing(at) => write!(f, "Outside readable game data at {at:X}"),
            Self::Ambiguous(name) => write!(f, "Ambiguous module ‘{name}’"),
            Self::Cancelled => write!(f, "Scan cancelled"),
            Self::ReadOnly => write!(f, "Session is read-only. Enable writes explicitly."),
            Self::Busy(msg) => write!(f, "Target process is busy: {msg}"),
            Self::Unsupported(msg) => write!(f, "Unsupported operation: {msg}"),
            Self::StaleBytes => write!(f, "Target memory bytes did not match expected bytes"),
            Self::Timeout => write!(f, "Timed out waiting for target thread to stop"),
            Self::PartialWrite {
                address,
                written,
                total,
            } => write!(
                f,
                "Partial write at {address:X}: {written} of {total} bytes written"
            ),
        }
    }
}
impl std::error::Error for AccessError {}
pub(super) fn classify(error: anyhow::Error) -> anyhow::Error {
    classify_at(error, 0)
}

pub(super) fn classify_at(error: anyhow::Error, at: u64) -> anyhow::Error {
    if let Some(io) = error.downcast_ref::<std::io::Error>() {
        match io.raw_os_error() {
            Some(3) => return error.context(AccessError::Closed),
            Some(5 | 14) => return error.context(AccessError::Missing(at)),
            _ => (),
        }
    }
    match error.downcast_ref::<std::io::Error>().map(|e| e.kind()) {
        Some(std::io::ErrorKind::PermissionDenied) => error.context(AccessError::Denied),
        Some(std::io::ErrorKind::NotFound | std::io::ErrorKind::UnexpectedEof) => {
            error.context(AccessError::Closed)
        }
        _ => error,
    }
}

impl AccessError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Denied => "denied",
            Self::Closed => "closed",
            Self::Replaced => "replaced",
            Self::Missing(_) => "missing",
            Self::Ambiguous(_) => "ambiguous",
            Self::Cancelled => "cancelled",
            Self::ReadOnly => "read_only",
            Self::Busy(_) => "busy",
            Self::Unsupported(_) => "unsupported",
            Self::StaleBytes => "stale_bytes",
            Self::Timeout => "timeout",
            Self::PartialWrite { .. } => "partial_write",
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn permission_errors_are_distinct_from_exit() {
        for (kind, code) in [
            (std::io::ErrorKind::PermissionDenied, "denied"),
            (std::io::ErrorKind::NotFound, "closed"),
        ] {
            let error = classify(std::io::Error::from(kind).into());
            assert_eq!(error.downcast_ref::<AccessError>().unwrap().code(), code);
        }
        assert_eq!(AccessError::ReadOnly.code(), "read_only");
        let partial = AccessError::PartialWrite {
            address: 0x1000,
            written: 4,
            total: 8,
        };
        assert_eq!(partial.code(), "partial_write");
        assert_eq!(
            partial.to_string(),
            "Partial write at 1000: 4 of 8 bytes written"
        );
    }
}
