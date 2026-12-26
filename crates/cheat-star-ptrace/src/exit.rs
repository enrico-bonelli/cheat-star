//! Disarm hardware watchpoints before this process dies.
//!
//! Debug registers outlive their tracer. If the tracer disappears first, the
//! next hit raises a `SIGTRAP` that nobody handles and kills the target. A
//! normal exit, a crash or a termination signal therefore waits for every
//! debugger thread to detach. `SIGKILL` cannot be intercepted.

use crate::sys;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

/// Requests that end the process unless something handles them.
const REQUESTS: [i32; 4] = [libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGTERM];
const CRASHES: [i32; 5] = [
    libc::SIGSEGV,
    libc::SIGBUS,
    libc::SIGILL,
    libc::SIGFPE,
    libc::SIGABRT,
];
const POLL: Duration = Duration::from_millis(1);
const MAX_POLLS: usize = 1000;

/// Debugger threads that may have armed registers.
static ARMED: AtomicUsize = AtomicUsize::new(0);
/// The process is going away: every debugger thread must detach now.
static LEAVING: AtomicBool = AtomicBool::new(false);
/// Signal to deliver again once the last debugger thread has detached.
static REQUESTED: AtomicI32 = AtomicI32::new(0);

pub(crate) fn leaving() -> bool {
    LEAVING.load(SeqCst)
}

/// Held by a debugger thread from before it arms until after it detaches.
pub(crate) struct Armed;

impl Armed {
    pub(crate) fn new() -> Self {
        static INSTALL: Once = Once::new();
        INSTALL.call_once(|| {
            sys::on_exit(at_exit);
            for signal in REQUESTS {
                sys::handle_if_default(signal, requested);
            }
            for signal in CRASHES {
                sys::handle_crash(signal);
            }
        });
        // A handler on this thread would wait for itself.
        sys::block_signals(&REQUESTS);
        sys::block_signals(&CRASHES);
        ARMED.fetch_add(1, SeqCst);
        Self
    }
}

impl Drop for Armed {
    fn drop(&mut self) {
        if ARMED.fetch_sub(1, SeqCst) == 1 {
            finish_request();
        }
    }
}

fn finish_request() {
    let signal = REQUESTED.load(SeqCst);
    if signal != 0 {
        sys::die_by(signal);
    }
}

/// Async-signal-safe: atomics and `nanosleep` only.
pub(crate) fn wait_disarmed() {
    LEAVING.store(true, SeqCst);
    for _ in 0..MAX_POLLS {
        if ARMED.load(SeqCst) == 0 {
            return;
        }
        sys::signal_safe_sleep(POLL);
    }
}

extern "C" fn at_exit() {
    wait_disarmed();
}

/// Never waits: the interrupted thread may hold a lock the debugger needs.
extern "C" fn requested(signal: i32) {
    REQUESTED.store(signal, SeqCst);
    LEAVING.store(true, SeqCst);
    if ARMED.load(SeqCst) == 0 {
        sys::die_by(signal);
    }
}
