//! Per-run virtual time. A timer has at most one pending deadline, so rescheduling
//! and cancellation leave no stale events. Keys precede timers at a tie.
use super::responses::KeyEvent;
use mlua::{Error, UserData, UserDataMethods};
use serde::Serialize;
use std::{
    collections::{BTreeSet, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::Instant,
};

const MAX_TIMERS: usize = 256;
const MAX_CALLBACKS: usize = 4096;
const MAX_LIVE_PULSE_CALLBACKS: usize = 256;

#[derive(Default, Debug, Serialize)]
pub struct TimerReport {
    pub elapsed_ms: u64,
    pub callbacks: usize,
}

#[derive(Default)]
pub(super) struct Clock {
    duration: u32,
    start: Option<u64>,
    keys: VecDeque<KeyEvent>,
    pub report: TimerReport,
    deadlines: Vec<Option<u64>>,
    queue: BTreeSet<(u64, usize)>,
    live_origin: Option<Instant>,
    active_timers: Option<Arc<AtomicUsize>>,
    free_ids: Vec<usize>,
    pulse_callbacks: usize,
}

impl Clock {
    pub fn new(duration: u32, keys: &[KeyEvent]) -> anyhow::Result<Self> {
        anyhow::ensure!(
            keys.last().is_none_or(|key| key.at_ms <= duration),
            "Keyboard event outside --advance-ms window"
        );
        Ok(Self {
            duration,
            keys: keys.iter().copied().collect(),
            ..Self::default()
        })
    }

    pub fn new_live(active_timers: Arc<AtomicUsize>) -> Self {
        active_timers.store(0, Relaxed);
        Self {
            live_origin: Some(Instant::now()),
            active_timers: Some(active_timers),
            ..Self::default()
        }
    }

    fn sync_live_clock(&mut self) {
        if let Some(origin) = self.live_origin {
            let elapsed = origin.elapsed().as_millis() as u64;
            if elapsed > self.report.elapsed_ms {
                self.report.elapsed_ms = elapsed;
            }
        }
    }

    fn update_active_counter(&self) {
        if let Some(counter) = &self.active_timers {
            counter.store(self.queue.len(), Relaxed);
        }
    }

    pub fn begin_live_pulse(&mut self) -> usize {
        self.sync_live_clock();
        self.pulse_callbacks = 0;
        self.report.callbacks
    }

    pub fn active_timer_count(&self) -> usize {
        self.queue.len()
    }

    fn allocate(&mut self) -> mlua::Result<usize> {
        if self.live_origin.is_some()
            && let Some(id) = self.free_ids.pop()
        {
            return Ok(id);
        }
        let id = self.deadlines.len();
        if id >= MAX_TIMERS {
            return Err(Error::runtime("Lua timer creation limit exceeded"));
        }
        self.deadlines.push(None);
        Ok(id)
    }

    fn release(&mut self, id: usize) {
        if self.live_origin.is_none() || id >= self.deadlines.len() {
            return;
        }
        if let Some(old) = self.deadlines[id].take() {
            self.queue.remove(&(old, id));
        }
        if !self.free_ids.contains(&id) {
            self.free_ids.push(id);
        }
        self.update_active_counter();
    }

    fn schedule(&mut self, id: usize, delay: Option<u32>) -> mlua::Result<()> {
        self.sync_live_clock();
        let slot = self
            .deadlines
            .get_mut(id)
            .ok_or_else(|| Error::runtime("Unknown timer"))?;
        if let Some(old) = slot.take() {
            self.queue.remove(&(old, id));
        }
        if let Some(delay) = delay.filter(|&d| d > 0) {
            let at = self.report.elapsed_ms + u64::from(delay);
            self.queue.insert((at, id));
            *slot = Some(at);
        }
        self.update_active_counter();
        Ok(())
    }

    // A pump during setup only services timers already due. Input times are
    // relative to activation, and ties go to keys in their original order.
    fn next_due(&mut self, pump: bool) -> mlua::Result<(Option<usize>, Option<u8>, Option<bool>)> {
        if self.live_origin.is_some() {
            self.sync_live_clock();
            let now = self.report.elapsed_ms;
            let Some((at, id)) = self.queue.first().copied().filter(|(at, _)| *at <= now) else {
                return Ok((None, None, None));
            };
            if self.pulse_callbacks >= MAX_LIVE_PULSE_CALLBACKS {
                return Ok((None, None, None));
            }
            self.queue.pop_first();
            self.deadlines[id] = None;
            self.report.elapsed_ms = self.report.elapsed_ms.max(at);
            self.pulse_callbacks += 1;
            self.report.callbacks += 1;
            self.update_active_counter();
            return Ok((Some(id), None, None));
        }
        let now = self.report.elapsed_ms;
        let end = self
            .start
            .map_or(now, |start| start + u64::from(self.duration));
        let limit = if pump { now.min(end) } else { end };
        let timer = self.queue.first().copied().filter(|(at, _)| *at <= limit);
        if let (Some(start), Some(event)) = (self.start, self.keys.front().copied()) {
            let at = start + u64::from(event.at_ms);
            if at <= limit && timer.is_none_or(|(due, _)| at <= due) {
                self.keys.pop_front();
                self.report.elapsed_ms = now.max(at);
                return Ok((None, Some(event.key.get()), Some(event.down)));
            }
        }
        let Some((at, id)) = timer else {
            self.report.elapsed_ms = now.max(limit);
            return Ok((None, None, None));
        };
        if self.report.callbacks >= MAX_CALLBACKS {
            return Err(Error::runtime("Lua timer callback limit exceeded"));
        }
        self.queue.pop_first();
        self.deadlines[id] = None;
        self.report.elapsed_ms = self.report.elapsed_ms.max(at);
        self.report.callbacks += 1;
        Ok((Some(id), None, None))
    }
}

// Only the built-in adapter receives this userdata. It releases each mutable
// borrow before invoking user callbacks, including callbacks that set timers.
impl UserData for Clock {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_mut("now", |_, clock, ()| {
            clock.sync_live_clock();
            Ok(clock.report.elapsed_ms)
        });
        methods.add_method_mut("sleep", |_, clock, delay: u32| {
            if clock.live_origin.is_some() {
                clock.sync_live_clock();
            } else {
                clock.report.elapsed_ms += u64::from(delay);
            }
            Ok(())
        });
        // The CLI dispatch window begins after initialization. Sleeping in
        // a callback can make other timers late, but never moves time back.
        methods.add_method_mut("begin_dispatch", |_, clock, ()| {
            clock.start = Some(clock.report.elapsed_ms);
            Ok(clock.duration > 0 || !clock.keys.is_empty())
        });
        methods.add_method_mut("allocate", |_, clock, ()| clock.allocate());
        methods.add_method_mut("release", |_, clock, id: usize| {
            clock.release(id);
            Ok(())
        });
        methods.add_method_mut("schedule", |_, clock, (id, delay)| {
            clock.schedule(id, delay)
        });
        methods.add_method_mut("next_due", |_, clock, pump| clock.next_due(pump));
    }
}
