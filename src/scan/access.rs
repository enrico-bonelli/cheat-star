use std::fmt;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccessError {
    Denied,
    Closed,
    Replaced,
    Missing(u64),
    Ambiguous(String),
    Cancelled,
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
        }
    }
}
impl std::error::Error for AccessError {}
pub(super) fn classify(error: anyhow::Error) -> anyhow::Error {
    match error.downcast_ref::<std::io::Error>().map(|e| e.kind()) {
        Some(std::io::ErrorKind::PermissionDenied) => error.context(AccessError::Denied),
        Some(std::io::ErrorKind::NotFound) => error.context(AccessError::Closed),
        _ => error,
    }
}
