//! Process-wide in-memory PID mutual exclusion guard.
//!
//! Prevents concurrent `StopAll` remote syscall transactions and an active
//! [`crate::HwWatcher`] from double-seizing the same target PID inside the same
//! Cheat Star process.

use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::error::PtraceError;

static ACTIVE_PIDS: Mutex<BTreeMap<u32, &'static str>> = Mutex::new(BTreeMap::new());

/// RAII lock ensuring at most one ptrace session controls a given target PID at
/// a time within this process.
#[derive(Debug)]
pub struct PidGuard {
    pid: u32,
}

impl PidGuard {
    /// Acquires exclusive in-process ptrace ownership for `pid`.
    ///
    /// Returns [`PtraceError::InvalidArgument`] if `pid == 0` and
    /// [`PtraceError::Busy`] if another active transaction or watcher already
    /// holds the lock for `pid`.
    pub fn acquire(pid: u32, owner: &'static str) -> Result<Self, PtraceError> {
        if pid == 0 {
            return Err(PtraceError::InvalidArgument(
                "target pid must be non-zero".into(),
            ));
        }
        let mut active = ACTIVE_PIDS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = active.get(&pid) {
            return Err(PtraceError::Busy(format!(
                "pid {pid} is already locked by {existing}"
            )));
        }
        active.insert(pid, owner);
        Ok(Self { pid })
    }

    /// Returns the locked target PID.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Returns whether `pid` is currently locked by an active `PidGuard`.
    pub fn is_locked(pid: u32) -> bool {
        let active = ACTIVE_PIDS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        active.contains_key(&pid)
    }
}

impl Drop for PidGuard {
    fn drop(&mut self) {
        let mut active = ACTIVE_PIDS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        active.remove(&self.pid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_zero_pid() {
        let err = PidGuard::acquire(0, "test").unwrap_err();
        assert!(matches!(err, PtraceError::InvalidArgument(_)));
    }

    #[test]
    fn mutual_exclusion_and_release() {
        let pid = u32::MAX - 7;
        assert!(!PidGuard::is_locked(pid));
        {
            let guard = PidGuard::acquire(pid, "HwWatcher").expect("first lock succeeds");
            assert_eq!(guard.pid(), pid);
            assert!(PidGuard::is_locked(pid));

            let err = PidGuard::acquire(pid, "StopAll").unwrap_err();
            assert!(matches!(err, PtraceError::Busy(ref msg) if msg.contains("HwWatcher")));
        }
        assert!(!PidGuard::is_locked(pid));
        let guard2 = PidGuard::acquire(pid, "StopAll").expect("re-acquire after drop succeeds");
        assert_eq!(guard2.pid(), pid);
    }
}
