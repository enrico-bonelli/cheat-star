//! Background value freezer for live writable Linux sessions.
use super::{AccessError, Session, Watch};
use anyhow::{Result, ensure};
use std::{
    collections::BTreeMap,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub const MIN_INTERVAL: Duration = Duration::from_millis(10);
pub const MAX_INTERVAL: Duration = Duration::from_millis(5000);
pub const DEFAULT_INTERVAL: Duration = Duration::from_millis(50);
pub const LIMIT: usize = 256;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FreezeStatus {
    pub active: usize,
    pub writes: u64,
    pub fatal: Option<String>,
    pub errors: BTreeMap<usize, String>,
}

struct FrozenItem {
    plan: Watch,
    value: String,
}

#[derive(Default)]
struct Inner {
    items: BTreeMap<usize, FrozenItem>,
    symbols: BTreeMap<String, u64>,
    symbols_generation: u64,
    writes: u64,
    fatal: Option<String>,
    errors: BTreeMap<usize, String>,
    in_flight_worker: Option<usize>,
    in_flight_set: Option<usize>,
    stopped: bool,
}

#[cfg(test)]
type FakeWriter = Arc<dyn Fn(&Watch, &BTreeMap<String, u64>, &str) -> Result<()> + Send + Sync>;

#[derive(Clone)]
enum Writer {
    Live(Arc<Session>),
    #[cfg(test)]
    Fake(FakeWriter),
}

impl Writer {
    fn write(&self, plan: &Watch, symbols: &BTreeMap<String, u64>, value: &str) -> Result<()> {
        match self {
            Self::Live(session) => session.write_watch(plan, symbols, value).map(|_| ()),
            #[cfg(test)]
            Self::Fake(f) => f(plan, symbols, value),
        }
    }
}

pub struct Freezer {
    writer: Writer,
    set_lock: Mutex<()>,
    state: Arc<(Mutex<Inner>, Condvar)>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Freezer {
    pub const DEFAULT_INTERVAL: Duration = DEFAULT_INTERVAL;
    pub const MIN_INTERVAL: Duration = MIN_INTERVAL;
    pub const MAX_INTERVAL: Duration = MAX_INTERVAL;
    pub const LIMIT: usize = LIMIT;

    pub fn new(session: Arc<Session>, interval: Duration) -> Result<Self> {
        ensure!(session.is_writable(), AccessError::ReadOnly);
        Self::start(Writer::Live(session), interval)
    }

    fn start(writer: Writer, interval: Duration) -> Result<Self> {
        let interval = interval.clamp(MIN_INTERVAL, MAX_INTERVAL);
        let state = Arc::new((Mutex::new(Inner::default()), Condvar::new()));
        let shared = state.clone();
        let worker_writer = writer.clone();
        let handle = thread::Builder::new()
            .name("freeze".into())
            .spawn(move || worker_loop(worker_writer, interval, shared))?;
        Ok(Self {
            writer,
            set_lock: Mutex::new(()),
            state,
            worker: Mutex::new(Some(handle)),
        })
    }

    pub fn set(&self, id: usize, plan: Watch, value: String) -> Result<()> {
        let _serial = self.set_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (lock, cvar) = &*self.state;
        let symbols = {
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                ensure!(!guard.stopped, "Freezer is stopped");
                if let Some(fatal) = &guard.fatal {
                    anyhow::bail!("{fatal}");
                }
                ensure!(
                    guard.items.contains_key(&id) || guard.items.len() < LIMIT,
                    "Freeze limit reached"
                );
                if guard.in_flight_worker == Some(id) {
                    guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                guard.in_flight_set = Some(id);
                break guard.symbols.clone();
            }
        };
        let in_flight = InFlightGuard {
            state: &self.state,
            slot: InFlightSlot::Set,
            active: true,
        };

        // Validate and apply synchronously so invalid inputs, read-only sessions,
        // or exited processes fail immediately with the underlying error.
        self.writer.write(&plan, &symbols, &value)?;

        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        in_flight.clear(&mut guard);
        ensure!(!guard.stopped, "Freezer is stopped");
        if let Some(fatal) = &guard.fatal {
            anyhow::bail!("{fatal}");
        }
        ensure!(
            guard.items.contains_key(&id) || guard.items.len() < LIMIT,
            "Freeze limit reached"
        );
        guard.items.insert(id, FrozenItem { plan, value });
        guard.errors.remove(&id);
        guard.writes = guard.writes.saturating_add(1);
        cvar.notify_all();
        Ok(())
    }

    pub fn remove(&self, id: usize) -> bool {
        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut removed = guard.items.remove(&id).is_some();
        guard.errors.remove(&id);
        if removed {
            cvar.notify_all();
        }
        while guard.in_flight_worker == Some(id) || guard.in_flight_set == Some(id) {
            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
            if guard.items.remove(&id).is_some() {
                removed = true;
                guard.errors.remove(&id);
                cvar.notify_all();
            }
        }
        removed
    }

    pub fn clear(&self) {
        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if !guard.items.is_empty() || !guard.errors.is_empty() {
                guard.items.clear();
                guard.errors.clear();
                cvar.notify_all();
            }
            if guard.in_flight_worker.is_none() && guard.in_flight_set.is_none() {
                break;
            }
            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub fn retain<F: FnMut(usize, &Watch) -> bool>(&self, mut f: F) {
        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let before = guard.items.len();
            guard.items.retain(|&id, item| f(id, &item.plan));
            let keys: Vec<usize> = guard.items.keys().copied().collect();
            guard.errors.retain(|id, _| keys.binary_search(id).is_ok());
            if guard.items.len() != before {
                cvar.notify_all();
            }
            let worker_conflict = guard
                .in_flight_worker
                .is_some_and(|id| !guard.items.contains_key(&id));
            let set_conflict = guard
                .in_flight_set
                .is_some_and(|id| !guard.items.contains_key(&id));
            if !worker_conflict && !set_conflict {
                break;
            }
            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub fn remap(&self, key_map: &BTreeMap<usize, usize>) {
        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        while guard.in_flight_worker.is_some() || guard.in_flight_set.is_some() {
            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        if guard.items.is_empty() && guard.errors.is_empty() {
            return;
        }
        let old_items = std::mem::take(&mut guard.items);
        let old_errors = std::mem::take(&mut guard.errors);
        for (old_id, item) in old_items {
            if let Some(&new_id) = key_map.get(&old_id) {
                guard.items.insert(new_id, item);
            }
        }
        for (old_id, err) in old_errors {
            if let Some(&new_id) = key_map.get(&old_id) {
                guard.errors.insert(new_id, err);
            }
        }
        cvar.notify_all();
    }

    pub fn contains(&self, id: usize) -> bool {
        let (lock, _) = &*self.state;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.items.contains_key(&id)
    }

    pub fn value(&self, id: usize) -> Option<String> {
        let (lock, _) = &*self.state;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.items.get(&id).map(|item| item.value.clone())
    }

    pub fn len(&self) -> usize {
        let (lock, _) = &*self.state;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn set_symbols(&self, symbols: BTreeMap<String, u64>) {
        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.symbols = symbols;
        guard.symbols_generation = guard.symbols_generation.wrapping_add(1);
        cvar.notify_all();
        while guard.in_flight_worker.is_some() || guard.in_flight_set.is_some() {
            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub fn status(&self) -> FreezeStatus {
        let (lock, _) = &*self.state;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        FreezeStatus {
            active: guard.items.len(),
            writes: guard.writes,
            fatal: guard.fatal.clone(),
            errors: guard.errors.clone(),
        }
    }

    pub fn stop(&self) {
        let (lock, cvar) = &*self.state;
        {
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.stopped = true;
            guard.items.clear();
            guard.errors.clear();
            cvar.notify_all();
            while guard.in_flight_set.is_some() {
                guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
        }
        let mut worker = self.worker.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(handle) = worker.take()
            && handle.thread().id() != thread::current().id()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for Freezer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn is_session_fatal(err: &anyhow::Error) -> bool {
    let is_fatal_access = |a: &AccessError| {
        matches!(
            a,
            AccessError::Closed
                | AccessError::Replaced
                | AccessError::Denied
                | AccessError::ReadOnly
        )
    };
    if err
        .downcast_ref::<AccessError>()
        .is_some_and(is_fatal_access)
    {
        return true;
    }
    err.chain().any(|cause| {
        if let Some(access) = cause.downcast_ref::<AccessError>() {
            return is_fatal_access(access);
        }
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            return io.raw_os_error() == Some(3)
                || matches!(
                    io.kind(),
                    std::io::ErrorKind::PermissionDenied
                        | std::io::ErrorKind::NotFound
                        | std::io::ErrorKind::UnexpectedEof
                );
        }
        false
    })
}

#[derive(Clone, Copy)]
enum InFlightSlot {
    Worker,
    Set,
}

struct InFlightGuard<'a> {
    state: &'a (Mutex<Inner>, Condvar),
    slot: InFlightSlot,
    active: bool,
}

impl<'a> InFlightGuard<'a> {
    fn clear(mut self, guard: &mut Inner) {
        match self.slot {
            InFlightSlot::Worker => guard.in_flight_worker = None,
            InFlightSlot::Set => guard.in_flight_set = None,
        }
        self.state.1.notify_all();
        self.active = false;
    }
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            let mut guard = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
            match self.slot {
                InFlightSlot::Worker => guard.in_flight_worker = None,
                InFlightSlot::Set => guard.in_flight_set = None,
            }
            self.state.1.notify_all();
        }
    }
}

fn worker_loop(writer: Writer, interval: Duration, state: Arc<(Mutex<Inner>, Condvar)>) {
    let (lock, cvar) = &*state;
    loop {
        let (ids, mut symbols, mut sweep_gen) = {
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if guard.stopped {
                    return;
                }
                if guard.items.is_empty() || guard.fatal.is_some() {
                    guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                break;
            }
            (
                guard.items.keys().copied().collect::<Vec<_>>(),
                guard.symbols.clone(),
                guard.symbols_generation,
            )
        };

        let mut fatal = false;
        for id in ids {
            let entry = {
                let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                if guard.stopped || guard.fatal.is_some() {
                    break;
                }
                if guard.symbols_generation != sweep_gen {
                    symbols = guard.symbols.clone();
                    sweep_gen = guard.symbols_generation;
                }
                if guard.in_flight_set == Some(id) {
                    None
                } else if let Some((plan, value)) = guard
                    .items
                    .get(&id)
                    .map(|item| (item.plan.clone(), item.value.clone()))
                {
                    guard.in_flight_worker = Some(id);
                    Some((plan, value))
                } else {
                    None
                }
            };
            let Some((plan, value)) = entry else {
                continue;
            };
            let in_flight = InFlightGuard {
                state: &state,
                slot: InFlightSlot::Worker,
                active: true,
            };
            let result = writer.write(&plan, &symbols, &value);
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            in_flight.clear(&mut guard);
            if guard.stopped {
                return;
            }
            match result {
                Ok(_) => {
                    guard.writes = guard.writes.saturating_add(1);
                    guard.errors.remove(&id);
                }
                Err(err) => {
                    if is_session_fatal(&err) {
                        guard.items.clear();
                        guard.errors.clear();
                        guard.fatal = Some(format!("{err:#}"));
                        cvar.notify_all();
                        fatal = true;
                        break;
                    }
                    if guard.items.contains_key(&id) {
                        guard.errors.insert(id, format!("{err:#}"));
                    }
                }
            }
        }

        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if guard.stopped {
            return;
        }
        if fatal {
            continue;
        }
        if !guard.items.is_empty() {
            let deadline = Instant::now() + interval;
            while !guard.stopped && !guard.items.is_empty() && guard.fatal.is_none() {
                let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                    break;
                };
                if remaining.is_zero() {
                    break;
                }
                let (next, timeout) = cvar
                    .wait_timeout(guard, remaining)
                    .unwrap_or_else(|e| e.into_inner());
                guard = next;
                if timeout.timed_out() {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Address, scan::Kind};
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc,
    };

    fn dummy_watch(loc: u64) -> Watch {
        Watch::from(Address {
            location: loc,
            kind: Kind::I32,
            bytes: 4,
        })
    }

    #[test]
    fn remove_clear_and_retain_wait_for_in_flight_write_barrier() {
        for mode in ["remove", "clear", "retain"] {
            let (entered_tx, entered_rx) = mpsc::channel::<()>();
            let (release_tx, release_rx) = mpsc::channel::<()>();
            let release_rx = Mutex::new(release_rx);
            let calls = Arc::new(AtomicUsize::new(0));
            let worker_write_done = Arc::new(AtomicBool::new(false));

            let calls_clone = calls.clone();
            let done_clone = worker_write_done.clone();
            let freezer = Arc::new(
                Freezer::start(
                    Writer::Fake(Arc::new(move |_, _, _| {
                        // First call is synchronous `set()`; second call is the background worker.
                        if calls_clone.fetch_add(1, SeqCst) == 1 {
                            let _ = entered_tx.send(());
                            let _ = release_rx.lock().unwrap().recv();
                            done_clone.store(true, SeqCst);
                        }
                        Ok(())
                    })),
                    MIN_INTERVAL,
                )
                .unwrap(),
            );

            freezer.set(1, dummy_watch(0x1000), "42".into()).unwrap();
            entered_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("worker did not enter write");

            let (barrier_tx, barrier_rx) = mpsc::channel();
            let f = freezer.clone();
            let handle = thread::spawn(move || {
                match mode {
                    "remove" => {
                        assert!(f.remove(1));
                    }
                    "clear" => f.clear(),
                    "retain" => f.retain(|id, _| id != 1),
                    _ => unreachable!(),
                }
                let _ = barrier_tx.send(());
            });

            // Barrier MUST NOT complete while the in-flight worker write is blocked.
            assert!(
                barrier_rx.recv_timeout(Duration::from_millis(40)).is_err(),
                "{mode} returned before in-flight write finished"
            );
            assert!(!worker_write_done.load(SeqCst));

            // Releasing the worker write lets the barrier return, and by then the write is done.
            release_tx.send(()).unwrap();
            barrier_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("barrier did not unblock");
            assert!(worker_write_done.load(SeqCst));
            handle.join().unwrap();
            freezer.stop();
        }
    }

    #[test]
    fn set_performs_no_writes_when_stopped_fatal_or_at_limit() {
        let write_count = Arc::new(AtomicUsize::new(0));
        let rejected_writes = Arc::new(AtomicUsize::new(0));
        let rejected_watch = dummy_watch(0x9000);
        let fail_fatal = Arc::new(AtomicBool::new(false));
        let wc = write_count.clone();
        let rw = rejected_writes.clone();
        let target_rejected = rejected_watch.clone();
        let ff = fail_fatal.clone();
        let freezer = Freezer::start(
            Writer::Fake(Arc::new(move |plan, _, _| {
                wc.fetch_add(1, SeqCst);
                if plan == &target_rejected {
                    rw.fetch_add(1, SeqCst);
                }
                if ff.load(SeqCst) {
                    anyhow::bail!(AccessError::Closed);
                }
                Ok(())
            })),
            MAX_INTERVAL,
        )
        .unwrap();

        // Fill up to LIMIT.
        for id in 0..LIMIT {
            freezer
                .set(id, dummy_watch(0x1000 + id as u64 * 4), "1".into())
                .unwrap();
        }
        // 257th distinct id fails BEFORE invoking writer.
        assert!(
            freezer
                .set(LIMIT, rejected_watch.clone(), "1".into())
                .is_err()
        );
        assert_eq!(rejected_writes.load(SeqCst), 0);

        // Updating an existing id at LIMIT still succeeds.
        freezer.set(0, dummy_watch(0x1000), "2".into()).unwrap();

        // Stopped freezer rejects BEFORE invoking writer (worker joined).
        freezer.stop();
        let after_stop = write_count.load(SeqCst);
        assert!(freezer.set(0, dummy_watch(0x1000), "3".into()).is_err());
        assert_eq!(write_count.load(SeqCst), after_stop);

        // Fatal freezer rejects BEFORE invoking writer.
        let fatal_writes = Arc::new(AtomicUsize::new(0));
        let fw = fatal_writes.clone();
        let fatal_flag = Arc::new(AtomicBool::new(false));
        let fl = fatal_flag.clone();
        let f2 = Freezer::start(
            Writer::Fake(Arc::new(move |_, _, _| {
                fw.fetch_add(1, SeqCst);
                if fl.load(SeqCst) {
                    anyhow::bail!(AccessError::Closed);
                }
                Ok(())
            })),
            MIN_INTERVAL,
        )
        .unwrap();
        f2.set(1, dummy_watch(0x1000), "1".into()).unwrap();
        fatal_flag.store(true, SeqCst);
        let deadline = Instant::now() + Duration::from_secs(2);
        while f2.status().fatal.is_none() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        let count_after_fatal = fatal_writes.load(SeqCst);
        assert!(f2.set(2, dummy_watch(0x2000), "2".into()).is_err());
        assert_eq!(fatal_writes.load(SeqCst), count_after_fatal);
        f2.stop();
    }

    #[test]
    fn partial_write_wrapping_closed_is_treated_as_fatal() {
        let err = anyhow::Error::new(AccessError::Closed).context(AccessError::PartialWrite {
            address: 0x1000,
            written: 2,
            total: 4,
        });
        assert!(is_session_fatal(&err));
        let denied = super::super::access::classify_at(
            std::io::Error::from(std::io::ErrorKind::PermissionDenied).into(),
            0x1002,
        )
        .context(AccessError::PartialWrite {
            address: 0x1000,
            written: 2,
            total: 4,
        });
        assert!(is_session_fatal(&denied));
        let transient =
            super::super::access::classify_at(std::io::Error::from_raw_os_error(5).into(), 0x1002)
                .context(AccessError::PartialWrite {
                    address: 0x1000,
                    written: 2,
                    total: 4,
                });
        assert!(!is_session_fatal(&transient));
    }

    #[test]
    fn stop_waits_for_in_flight_set_before_returning() {
        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let write_count = Arc::new(AtomicUsize::new(0));
        let set_write_done = Arc::new(AtomicBool::new(false));

        let wc = write_count.clone();
        let done = set_write_done.clone();
        let freezer = Arc::new(
            Freezer::start(
                Writer::Fake(Arc::new(move |_, _, _| {
                    let n = wc.fetch_add(1, SeqCst);
                    if n == 0 {
                        let _ = entered_tx.send(());
                        let _ = release_rx.lock().unwrap().recv();
                        done.store(true, SeqCst);
                    }
                    Ok(())
                })),
                MIN_INTERVAL,
            )
            .unwrap(),
        );

        let f_set = freezer.clone();
        let set_handle = thread::spawn(move || f_set.set(1, dummy_watch(0x1000), "42".into()));

        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("set() did not enter writer");

        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let f_stop = freezer.clone();
        let stop_handle = thread::spawn(move || {
            f_stop.stop();
            let _ = stop_tx.send(());
        });

        // stop() MUST NOT return while set() is still executing write().
        assert!(
            stop_rx.recv_timeout(Duration::from_millis(40)).is_err(),
            "stop() returned while set() write was still in flight"
        );
        assert!(!set_write_done.load(SeqCst));

        // Releasing set() allows stop() to finish, with zero writes afterwards.
        release_tx.send(()).unwrap();
        stop_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("stop() did not unblock after set() finished");
        assert!(set_write_done.load(SeqCst));

        let writes_after_stop = write_count.load(SeqCst);
        assert_eq!(writes_after_stop, 1);
        assert!(set_handle.join().unwrap().is_err());
        stop_handle.join().unwrap();

        // Any subsequent set() fails with zero writes.
        assert!(freezer.set(1, dummy_watch(0x1000), "99".into()).is_err());
        thread::sleep(Duration::from_millis(20));
        assert_eq!(write_count.load(SeqCst), writes_after_stop);
    }

    #[test]
    fn set_update_waits_for_in_flight_worker_write_so_old_never_overwrites_new() {
        let (worker_entered_tx, worker_entered_rx) = mpsc::channel::<()>();
        let (worker_release_tx, worker_release_rx) = mpsc::channel::<()>();
        let worker_release_rx = Mutex::new(worker_release_rx);
        let calls = Arc::new(AtomicUsize::new(0));
        let completed = Arc::new(Mutex::new(Vec::<String>::new()));

        let calls_clone = calls.clone();
        let completed_clone = completed.clone();
        let freezer = Arc::new(
            Freezer::start(
                Writer::Fake(Arc::new(move |_, _, value| {
                    let call_index = calls_clone.fetch_add(1, SeqCst);
                    if call_index == 0 {
                        // Initial synchronous set("old") seeds the freezer.
                        return Ok(());
                    }
                    if call_index == 1 {
                        // Background worker tick writing "old" blocks here.
                        let _ = worker_entered_tx.send(());
                        let _ = worker_release_rx.lock().unwrap().recv();
                    }
                    completed_clone.lock().unwrap().push(value.to_owned());
                    Ok(())
                })),
                MAX_INTERVAL,
            )
            .unwrap(),
        );

        let plan = dummy_watch(0x1000);
        freezer.set(1, plan.clone(), "old".into()).unwrap();
        worker_entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("worker did not enter write");

        let (set_done_tx, set_done_rx) = mpsc::channel::<()>();
        let f_set = freezer.clone();
        let plan_clone = plan.clone();
        let set_handle = thread::spawn(move || {
            f_set.set(1, plan_clone, "new".into()).unwrap();
            let _ = set_done_tx.send(());
        });

        // set("new") MUST wait while the worker's "old" write is in flight.
        assert!(
            set_done_rx.recv_timeout(Duration::from_millis(40)).is_err(),
            "set(\"new\") completed before in-flight worker \"old\" write finished"
        );

        // Releasing the worker lets "old" complete first, then set() writes "new".
        worker_release_tx.send(()).unwrap();
        set_done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("set(\"new\") did not complete after worker finished");
        set_handle.join().unwrap();
        freezer.stop();

        assert_eq!(*completed.lock().unwrap(), vec!["old", "new"]);
    }

    #[test]
    fn set_symbols_waits_for_in_flight_write_and_refreshes_mid_sweep() {
        let watch1 = dummy_watch(0x1000);
        let watch2 = dummy_watch(0x2000);
        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let (entry2_tx, entry2_rx) = mpsc::channel::<Option<u64>>();
        let (post_return_tx, post_return_rx) = mpsc::channel::<Option<u64>>();

        let watch2_writes = Arc::new(AtomicUsize::new(0));
        let arm_block = Arc::new(AtomicBool::new(false));
        let blocked_once = Arc::new(AtomicBool::new(false));
        let entry1_done = Arc::new(AtomicBool::new(false));
        let set_symbols_returned = Arc::new(AtomicBool::new(false));
        let entry1_foo = Arc::new(Mutex::new(None::<Option<u64>>));
        let entry2_seen = Arc::new(Mutex::new(Vec::<Option<u64>>::new()));
        let post_return_seen = Arc::new(Mutex::new(Vec::<Option<u64>>::new()));

        let w1 = watch1.clone();
        let w2 = watch2.clone();
        let w2_writes = watch2_writes.clone();
        let arm = arm_block.clone();
        let blocked = blocked_once.clone();
        let e1_done = entry1_done.clone();
        let returned = set_symbols_returned.clone();
        let e1_foo = entry1_foo.clone();
        let e2_seen = entry2_seen.clone();
        let post_seen = post_return_seen.clone();

        let freezer = Arc::new(
            Freezer::start(
                Writer::Fake(Arc::new(move |plan, symbols, _| {
                    let foo = symbols.get("foo").copied();
                    if returned.load(SeqCst) {
                        post_seen.lock().unwrap().push(foo);
                        let _ = post_return_tx.send(foo);
                    }
                    if plan == &w1 && arm.load(SeqCst) && !blocked.swap(true, SeqCst) {
                        *e1_foo.lock().unwrap() = Some(foo);
                        let _ = entered_tx.send(());
                        let _ = release_rx.lock().unwrap().recv();
                        e1_done.store(true, SeqCst);
                        return Ok(());
                    }
                    if plan == &w2 {
                        if e1_done.load(SeqCst) {
                            e2_seen.lock().unwrap().push(foo);
                            let _ = entry2_tx.send(foo);
                        } else if w2_writes.fetch_add(1, SeqCst) == 1 {
                            // First write of watch2 is synchronous set(2); second write is
                            // the worker completing a sweep after both entries are present,
                            // so the very next watch1 write starts a [1, 2] sweep.
                            arm.store(true, SeqCst);
                        }
                    }
                    Ok(())
                })),
                MIN_INTERVAL,
            )
            .unwrap(),
        );

        freezer.set_symbols(BTreeMap::from([("foo".into(), 99)]));
        freezer.set(1, watch1, "1".into()).unwrap();
        freezer.set(2, watch2, "2".into()).unwrap();

        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("worker did not enter entry 1 write");

        let (barrier_tx, barrier_rx) = mpsc::channel::<()>();
        let f_sym = freezer.clone();
        let ret_flag = set_symbols_returned.clone();
        let sym_handle = thread::spawn(move || {
            f_sym.set_symbols(BTreeMap::new());
            ret_flag.store(true, SeqCst);
            let _ = barrier_tx.send(());
        });

        // Wait until set_symbols() has installed the empty map and entered the barrier.
        let gen_deadline = Instant::now() + Duration::from_secs(2);
        while freezer.state.0.lock().unwrap().symbols_generation < 2 {
            assert!(
                Instant::now() < gen_deadline,
                "set_symbols() did not update symbols_generation in time"
            );
            thread::sleep(Duration::from_millis(1));
        }

        // set_symbols() MUST wait while entry 1 is still in flight.
        assert!(
            barrier_rx.recv_timeout(Duration::from_millis(40)).is_err(),
            "set_symbols() returned before in-flight entry 1 write finished"
        );
        assert!(!entry1_done.load(SeqCst));

        // Releasing entry 1 unblocks set_symbols(), and entry 2 in the same sweep sees None.
        release_tx.send(()).unwrap();
        barrier_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("set_symbols() did not unblock after entry 1 finished");
        sym_handle.join().unwrap();
        assert!(entry1_done.load(SeqCst));

        let entry2_first = entry2_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("worker did not write entry 2 after entry 1");
        assert_eq!(entry2_first, None);

        // Observe at least one write after set_symbols() returned and verify none see Some(99).
        let post_first = post_return_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("worker did not write after set_symbols() returned");
        assert_eq!(post_first, None);

        freezer.stop();

        assert_eq!(*entry1_foo.lock().unwrap(), Some(Some(99)));
        let e2_values = entry2_seen.lock().unwrap();
        assert!(!e2_values.is_empty());
        assert!(
            e2_values.iter().all(Option::is_none),
            "entry 2 observed stale symbol: {e2_values:?}"
        );
        let post_values = post_return_seen.lock().unwrap();
        assert!(!post_values.is_empty());
        assert!(
            post_values.iter().all(Option::is_none),
            "write after set_symbols() observed stale symbol: {post_values:?}"
        );
    }
}
