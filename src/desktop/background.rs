//! Script toggles started by global hotkeys, without waiting for the window.
//!
//! A hidden window draws no frames, so the hotkey thread cannot ask
//! [`ScriptRunner`] to run anything. The runner publishes what a toggle needs
//! while it is idle, jobs run here with the same planner and transaction, and
//! the runner applies the results on its next frame. Taking the published
//! state is what keeps window and hotkey jobs from overlapping.
use super::*;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, MutexGuard},
};

/// Everything needed to plan and run the next toggle.
pub(super) struct Ready {
    pub session: Arc<Session>,
    pub active: BTreeSet<usize>,
    pub symbols: BTreeMap<String, u64>,
    pub vm: Option<Arc<PersistentLiveLua>>,
    pub vm_map: VmKeyMap,
    pub cancel: Arc<AtomicBool>,
    pub versions: SharedVersions,
    pub profiles: cheat_star::lua::LuaProfiles,
    pub lua_timeout: Duration,
}

impl Ready {
    /// Follow records that scripts turned on or off by themselves.
    fn follow(&mut self, changes: &BTreeMap<usize, bool>) {
        for (key, (slot, _)) in &self.vm_map {
            match changes.get(slot) {
                Some(true) => {
                    self.active.insert(*key);
                }
                Some(false) => {
                    self.active.remove(key);
                }
                None => {}
            }
        }
    }
}

/// A finished job the window has not applied yet.
pub(super) struct Finished {
    pub outcome: ScriptJobOutcome,
    pub key_remap: BTreeMap<usize, usize>,
}

struct Running {
    in_flight: BTreeSet<usize>,
    key_remap: BTreeMap<usize, usize>,
    /// The table was re-keyed meanwhile, so the job's own state is outdated.
    rekeyed: bool,
}

#[derive(Default)]
struct State {
    closed: bool,
    table: Option<Arc<Table>>,
    ready: Option<Ready>,
    /// Why `ready` is missing.
    blocked: &'static str,
    running: Option<Running>,
    done: Vec<Finished>,
    /// Record changes made by scripts, by VM slot.
    changes: BTreeMap<usize, bool>,
    ui_rx: Option<UiPromptReceiver>,
}

#[derive(Default)]
pub(in crate::desktop) struct Background(Mutex<State>);

impl Background {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A job is running, or its result still has to reach the window.
    pub fn busy(&self) -> bool {
        let state = self.state();
        state.running.is_some() || !state.done.is_empty()
    }

    pub(super) fn running(&self) -> bool {
        self.state().running.is_some()
    }

    pub(super) fn is_running(&self, key: usize) -> bool {
        let state = self.state();
        state
            .running
            .as_ref()
            .is_some_and(|job| job.in_flight.contains(&key))
    }

    /// Reserve execution for the window. Fails while a hotkey job is pending.
    pub(super) fn claim(&self) -> bool {
        let mut state = self.state();
        if state.running.is_some() || !state.done.is_empty() {
            return false;
        }
        state.ready = None;
        state.blocked = "";
        true
    }

    /// Offer the current state to hotkeys, or withdraw it with a reason.
    pub(super) fn publish(&self, table: &Table, ready: Result<Ready, &'static str>) {
        let mut state = self.state();
        if state.closed || state.running.is_some() || !state.done.is_empty() {
            return;
        }
        match ready {
            Ok(ready) => {
                if state.table.as_deref() != Some(table) {
                    state.table = Some(Arc::new(table.clone()));
                }
                state.ready = Some(ready);
            }
            Err(reason) => {
                state.ready = None;
                state.blocked = reason;
            }
        }
    }

    pub(super) fn take_done(&self) -> Vec<Finished> {
        std::mem::take(&mut self.state().done)
    }

    pub(super) fn take_changes(&self) -> BTreeMap<usize, bool> {
        std::mem::take(&mut self.state().changes)
    }

    pub(super) fn take_ui_rx(&self) -> Option<UiPromptReceiver> {
        self.state().ui_rx.take()
    }

    pub(super) fn rekey(&self, key_map: &BTreeMap<usize, usize>) {
        let mut state = self.state();
        state.ready = None;
        state.table = None;
        let State { running, done, .. } = &mut *state;
        let remaps = done.iter_mut().map(|job| &mut job.key_remap);
        let current = running.as_mut().map(|job| {
            job.rekeyed = true;
            job.in_flight = job
                .in_flight
                .iter()
                .filter_map(|k| key_map.get(k).copied())
                .collect();
            &mut job.key_remap
        });
        for remap in remaps.chain(current) {
            for key in remap.values_mut() {
                if let Some(&next) = key_map.get(key) {
                    *key = next;
                }
            }
        }
    }

    /// Refuse further work and hand over results nobody has applied.
    pub(super) fn close(&self) -> Vec<Finished> {
        let (done, ui_rx) = {
            let mut state = self.state();
            state.closed = true;
            state.ready = None;
            (std::mem::take(&mut state.done), state.ui_rx.take())
        };
        // Dropping the receiver cancels a prompt that was never shown.
        drop(ui_rx);
        done
    }

    /// Toggle a record on a worker thread. `want` restricts the direction.
    /// Returns `Ok(false)` when there is nothing to do and a reason to
    /// translate when the toggle cannot run now. `finished` receives the script symbols
    /// and the first error.
    pub fn toggle(
        self: &Arc<Self>,
        ctx: Option<&Context>,
        key: usize,
        want: Option<bool>,
        finished: impl FnOnce(&BTreeMap<String, u64>, Option<&str>) + Send + 'static,
    ) -> Result<bool, &'static str> {
        let mut state = self.state();
        if state.running.is_some() {
            return Err("Script execution in progress");
        }
        let Some(mut ready) = state.ready.take() else {
            return Err(match state.blocked {
                // The window took the state and has not drawn a frame since.
                "" => "Script execution in progress",
                reason => reason,
            });
        };
        if let Some(vm) = &ready.vm {
            let changes = vm.take_entry_changes();
            ready.follow(&changes);
            state.changes.extend(changes);
        }
        let planned = state
            .table
            .as_deref()
            .ok_or("Invalid entry")
            .and_then(|table| plan(table, &ready, key, want));
        let (table, mut job) = match planned {
            Ok(Some(job)) => (state.table.clone(), job),
            Ok(None) => {
                state.ready = Some(ready);
                return Ok(false);
            }
            Err(reason) => {
                state.ready = Some(ready);
                return Err(reason);
            }
        };
        if let Some(table) = table.as_deref().filter(|_| job.needs_vm()) {
            let wake = ctx
                .cloned()
                .map(|ctx| Box::new(move || ctx.request_repaint()) as Box<dyn Fn() + Send + Sync>);
            let (bridge, rx) = ui_channel(wake);
            state.ui_rx = Some(rx);
            job.start_vm(table, Arc::new(bridge.with_clipboard_confirmation()));
        }
        state.running = Some(Running {
            in_flight: job.steps.iter().map(|s| s.key).collect(),
            key_remap: table
                .iter()
                .flat_map(|t| &t.entries)
                .map(|e| (e.key(), e.key()))
                .collect(),
            rekeyed: false,
        });
        drop(state);

        let shared = Arc::clone(self);
        let ctx = ctx.cloned();
        let spawned = thread::Builder::new()
            .name("hotkey-script".into())
            .spawn(move || {
                let root = job.root_key;
                let enable = job.enable;
                let outcome = catch_unwind(AssertUnwindSafe(|| job.run())).unwrap_or_else(|_| {
                    Some(ScriptJobOutcome {
                        enable,
                        committed_keys: Vec::new(),
                        cleared_keys: Vec::new(),
                        errors: vec![(root, "Script worker stopped unexpectedly".into())],
                        symbols: ready.symbols.clone(),
                        started_vm: None,
                        started_vm_map: None,
                        output: Vec::new(),
                    })
                });
                shared.finish(ready, outcome, ctx.as_ref(), finished);
                if let Some(ctx) = ctx {
                    ctx.request_repaint();
                }
            });
        if spawned.is_err() {
            self.state().running = None;
            return Err("Could not start script worker");
        }
        Ok(true)
    }

    fn finish(
        &self,
        mut ready: Ready,
        outcome: Option<ScriptJobOutcome>,
        ctx: Option<&Context>,
        finished: impl FnOnce(&BTreeMap<String, u64>, Option<&str>),
    ) {
        let mut state = self.state();
        let running = state.running.take();
        let Some(outcome) = outcome else {
            return;
        };
        if state.closed {
            drop(state);
            if let Some(vm) = outcome.started_vm {
                vm.shutdown();
            }
            return;
        }
        if let Some(vm) = &outcome.started_vm {
            pump_timers(vm, ctx);
            ready.vm = Some(Arc::clone(vm));
            if let Some(map) = &outcome.started_vm_map {
                ready.vm_map.clone_from(map);
            }
        }
        outcome.update_active(&mut ready.active, |key| key);
        ready.symbols.clone_from(&outcome.symbols);
        // This job supersedes what scripts did to the same records before it.
        for key in outcome.committed_keys.iter().chain(&outcome.cleared_keys) {
            if let Some((slot, _)) = ready.vm_map.get(key) {
                state.changes.remove(slot);
            }
        }
        if let Some(vm) = &ready.vm {
            let changes = vm.take_entry_changes();
            ready.follow(&changes);
            state.changes.extend(changes);
        }
        let error = outcome.errors.first().map(|(_, message)| message.clone());
        let symbols = outcome.symbols.clone();
        let (key_remap, rekeyed) = running
            .map(|job| (job.key_remap, job.rekeyed))
            .unwrap_or_default();
        state.done.push(Finished { outcome, key_remap });
        if !rekeyed {
            state.ready = Some(ready);
        }
        drop(state);
        finished(&symbols, error.as_deref());
    }
}

fn plan(
    table: &Table,
    ready: &Ready,
    key: usize,
    want: Option<bool>,
) -> Result<Option<Job>, &'static str> {
    let index = table
        .entries
        .iter()
        .position(|e| e.key() == key)
        .ok_or("Invalid entry")?;
    let enable = !ready.active.contains(&key);
    if want.is_some_and(|want| want != enable) {
        return Ok(None);
    }
    let mut job = Job::plan(table, index, enable, ready);
    if job.steps.is_empty() {
        return Ok(None);
    }
    if ready.vm.is_some() && !job.resolve_slots(&ready.vm_map) {
        return Err(
            "Table structure changed while scripts are active; deactivate active scripts to reload Lua",
        );
    }
    Ok(Some(job))
}
