//! Opt-in, non-blocking `.CT` script execution and group activation options.
//!
//! Opening a table never activates or executes any script automatically.
//! Execution requires both an attached `AccessMode::ReadWrite` session and an
//! explicit per-session user opt-in (`allow_scripts`), which resets automatically
//! on disconnect, process switch, read-only downgrade, or table reload.
mod background;
mod profiler;
use crate::desktop::forms::Windows;
use crate::desktop::{ACCENT, AMBER, MUTED, TEXT, focus_text, primary};
use crate::desktop::{i18n::tr, settings::LuaTimeout};
use anyhow::{Context as _, Result, ensure};
pub(super) use background::Background;
use cheat_star::{
    Entry, EntryOptions, Table,
    compat::{
        Script,
        repair::{Mismatch, VersionCheck},
        run_aa_record_session,
    },
    lua::{
        LivePulseReport, PersistentLiveLua, UiAnswer, UiBridge, UiPrompt, UiPromptReceiver,
        UiRequest, ui_channel,
    },
    scan::{Process, Session, WritePolicy},
};
use eframe::egui::{
    self, Align2, Button, Color32, Context, Key, RichText, ScrollArea, TextEdit, Ui,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc,
    },
    thread,
    time::Duration,
};

const POLL_INTERVAL: Duration = Duration::from_millis(25);
const TIMER_PULSE_INTERVAL: Duration = Duration::from_millis(50);
const MAX_LUA_LOG_LINES: usize = 20;

fn error_banner(ui: &mut Ui, title: &str, message: &str) -> bool {
    use crate::desktop::i18n::{lua_diagnostic, native_profile_rows, split_native_profile};
    let (detail, profile) = split_native_profile(message);
    let text = lua_diagnostic(detail);
    let (summary, trace) = text.split_once("\nstack traceback:").unwrap_or((&text, ""));
    ui.add(
        egui::Label::new(
            RichText::new(format!("{title}: {summary}"))
                .color(Color32::LIGHT_RED)
                .strong(),
        )
        .wrap(),
    );
    let dismiss = ui
        .horizontal_wrapped(|ui| {
            if ui.small_button(tr("Copy error")).clicked() {
                ui.ctx().copy_text(lua_diagnostic(message));
            }
            ui.small_button(tr("Dismiss")).clicked()
        })
        .inner;
    if !profile.is_empty() {
        egui::CollapsingHeader::new(tr("Native API timings"))
            .id_salt((title, "profile"))
            .show(ui, |ui| {
                ui.label(tr("API | calls | total ms | max ms"));
                ui.small(tr("μ = mean in ms · % of execution wall time"));
                ui.add(
                    egui::Label::new(RichText::new(native_profile_rows(profile)).monospace())
                        .wrap(),
                );
            });
    }
    if !trace.is_empty() {
        egui::CollapsingHeader::new(tr("Lua stack trace"))
            .id_salt(title)
            .show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(trace.trim()).monospace()).wrap());
            });
    }
    dismiss
}

/// Entries that present an interactive activation toggle in the table and inspector:
/// script entries and groups with `moActivateChildrenAsWell` or `moHideChildren`.
pub(super) fn is_toggleable(table: &Table, index: usize) -> bool {
    let Some(entry) = table.entries.get(index) else {
        return false;
    };
    let opts = entry.options();
    entry.script.is_some() || opts.activate_children || opts.hide_children
}

#[derive(Clone, Debug)]
struct Step {
    /// Record position in the table the VM was started from.
    vm_index: usize,
    key: usize,
    description: String,
    script: Option<String>,
}

impl Step {
    fn from_entry(index: usize, entry: &Entry) -> Self {
        Self {
            vm_index: index,
            key: entry.key(),
            description: if entry.description.value.is_empty() {
                format!("#{}", entry.id)
            } else {
                entry.description.value.clone()
            },
            script: entry.script.clone(),
        }
    }
}

type VmKeyMap = BTreeMap<usize, (usize, Option<String>)>;

fn snapshot_vm_key_map(table: &Table) -> VmKeyMap {
    table
        .entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.key(), (i, e.script.clone())))
        .collect()
}

struct ScriptJobOutcome {
    enable: bool,
    /// Keys whose active state transitioned to `enable` and stayed committed.
    committed_keys: Vec<usize>,
    /// Keys that must be removed from `active` (used when partial rollback or disable succeeds).
    cleared_keys: Vec<usize>,
    /// Per-key error messages to display in rows and Inspector.
    errors: Vec<(usize, String)>,
    /// Updated symbol table from AA/Lua execution.
    symbols: BTreeMap<String, u64>,
    /// Newly started persistent Lua VM (if lazily initialized during this job).
    started_vm: Option<Arc<PersistentLiveLua>>,
    /// Key -> (vm_index, script) mapping captured when `started_vm` was created.
    started_vm_map: Option<VmKeyMap>,
    /// Lua `print` / `showMessage` output emitted during this job.
    output: Vec<String>,
}

impl ScriptJobOutcome {
    fn update_active(&self, active: &mut BTreeSet<usize>, translate: impl Fn(usize) -> usize) {
        for &key in &self.cleared_keys {
            active.remove(&translate(key));
        }
        for &key in &self.committed_keys {
            if self.enable {
                active.insert(translate(key));
            } else {
                active.remove(&translate(key));
            }
        }
    }
}

/// A script that was not enabled, because the game has other code than the
/// script was written for.
pub(super) struct Refused {
    /// The record whose toggle was refused.
    pub root: usize,
    pub description: String,
    pub script: String,
    pub mismatches: Vec<Mismatch>,
}

#[derive(Default)]
struct Versions {
    /// Scripts the user enabled despite the warning, in this session.
    accepted: BTreeSet<String>,
    refused: Option<Refused>,
}

type SharedVersions = Arc<Mutex<Versions>>;

fn lock(versions: &Mutex<Versions>) -> std::sync::MutexGuard<'_, Versions> {
    versions.lock().unwrap_or_else(|e| e.into_inner())
}

/// A planned toggle that can run on any thread.
struct Job {
    root_key: usize,
    enable: bool,
    steps: Vec<Step>,
    table_has_lua: bool,
    session: Arc<Session>,
    symbols: BTreeMap<String, u64>,
    vm: Option<Arc<PersistentLiveLua>>,
    /// Set only when this job has to start the VM.
    table: Option<Table>,
    vm_map: Option<VmKeyMap>,
    bridge: Option<Arc<dyn UiBridge>>,
    cancel: Arc<AtomicBool>,
    versions: SharedVersions,
    profiles: cheat_star::lua::LuaProfiles,
    lua_timeout: Duration,
}

impl Job {
    fn plan(table: &Table, index: usize, enable: bool, ready: &background::Ready) -> Self {
        let steps = if enable {
            plan_activate_steps(table, &ready.active, index)
        } else {
            plan_deactivate_steps(table, &ready.active, index)
        };
        Self {
            root_key: table.entries[index].key(),
            enable,
            steps,
            table_has_lua: table.lua.as_deref().is_some_and(|s| !s.trim().is_empty()),
            session: Arc::clone(&ready.session),
            symbols: ready.symbols.clone(),
            vm: ready.vm.clone(),
            table: None,
            vm_map: None,
            bridge: None,
            cancel: Arc::clone(&ready.cancel),
            versions: Arc::clone(&ready.versions),
            profiles: ready.profiles.clone(),
            lua_timeout: ready.lua_timeout,
        }
    }

    fn uses_vm(&self, step: &Step) -> bool {
        step.script
            .as_deref()
            .is_some_and(|s| self.table_has_lua || Script::has_lua(s))
    }

    /// Point each step at its record in the running VM, so entry reorders
    /// never execute the wrong script. Returns false when the VM was started
    /// from a table that no longer matches.
    fn resolve_slots(&mut self, vm_map: &VmKeyMap) -> bool {
        for i in 0..self.steps.len() {
            if !self.uses_vm(&self.steps[i]) {
                continue;
            }
            let step = &mut self.steps[i];
            match vm_map.get(&step.key) {
                Some((slot, script)) if *script == step.script => step.vm_index = *slot,
                _ => return false,
            }
        }
        true
    }

    fn needs_vm(&self) -> bool {
        self.vm.is_none() && (self.table_has_lua || self.steps.iter().any(|s| self.uses_vm(s)))
    }

    fn start_vm(&mut self, table: &Table, bridge: Arc<dyn UiBridge>) {
        self.table = Some(table.clone());
        self.vm_map = Some(snapshot_vm_key_map(table));
        self.bridge = Some(bridge);
    }

    /// Returns `None` when the session ended before the job did.
    fn run(self) -> Option<ScriptJobOutcome> {
        let Self {
            root_key,
            enable,
            steps,
            table_has_lua,
            session,
            symbols,
            mut vm,
            mut table,
            vm_map,
            mut bridge,
            cancel,
            versions,
            profiles,
            lua_timeout,
        } = self;
        // Without an answer about the game's modules, scripts still run.
        let check = enable
            .then(|| {
                let scripts = steps.iter().filter_map(|s| s.script.as_deref());
                VersionCheck::new(&*session, scripts).ok()
            })
            .flatten();
        let mut started_vm = None;
        let mut output = Vec::new();
        let mut outcome =
            execute_transaction(root_key, enable, &steps, symbols, |step, enable, syms| {
                if cancel.load(SeqCst) {
                    anyhow::bail!("Script execution cancelled");
                }
                if let (true, Some(check), Some(script)) = (enable, &check, &step.script)
                    && !lock(&versions).accepted.contains(script)
                {
                    let mismatches = check.mismatches(script);
                    if !mismatches.is_empty() {
                        lock(&versions).refused = Some(Refused {
                            root: root_key,
                            description: step.description.clone(),
                            script: script.clone(),
                            mismatches,
                        });
                        anyhow::bail!("Not activated: made for another version of the game");
                    }
                }
                run_live_step(
                    &session,
                    &mut vm,
                    &mut started_vm,
                    &mut table,
                    &mut bridge,
                    &cancel,
                    table_has_lua,
                    step,
                    enable,
                    syms,
                    &mut output,
                    &profiles,
                    lua_timeout,
                )
            });
        if cancel.load(SeqCst) {
            if let Some(vm) = started_vm {
                vm.shutdown();
            }
            return None;
        }
        if started_vm.is_some() {
            outcome.started_vm_map = vm_map;
        }
        outcome.started_vm = started_vm;
        outcome.output = output;
        Some(outcome)
    }
}

/// Let the VM thread fire real-time timers without help from the window.
fn pump_timers(vm: &PersistentLiveLua, ctx: Option<&Context>) {
    let ctx = ctx.cloned();
    // A disconnected worker has no timers left to fire.
    let _ = vm.enable_auto_timers(TIMER_PULSE_INTERVAL, move || {
        if let Some(ctx) = &ctx {
            ctx.request_repaint();
        }
    });
}

struct PendingScriptJob {
    root_key: usize,
    in_flight: BTreeSet<usize>,
    /// Translates keys captured when the job started if the table is re-keyed mid-flight.
    key_remap: BTreeMap<usize, usize>,
    rx: mpsc::Receiver<ScriptJobOutcome>,
}

enum ActiveUiModal {
    Clipboard {
        buffer: String,
        focused: bool,
        request: Option<UiRequest>,
    },
    InputQuery {
        caption: String,
        prompt: String,
        buffer: String,
        focused: bool,
        request: Option<UiRequest>,
    },
    MessageDialog {
        title: String,
        message: String,
        kind: u32,
        buttons: Vec<String>,
        request: Option<UiRequest>,
    },
    SelectionList {
        title: String,
        caption: String,
        items: Vec<String>,
        selected: Option<usize>,
        request: Option<UiRequest>,
    },
}

impl ActiveUiModal {
    fn from_request(req: UiRequest) -> Option<Self> {
        match req.prompt.clone() {
            UiPrompt::InputQuery {
                caption,
                prompt,
                default_value,
            } => Some(Self::InputQuery {
                caption,
                prompt,
                buffer: default_value,
                focused: false,
                request: Some(req),
            }),
            UiPrompt::MessageDialog {
                title,
                message,
                kind,
                buttons,
            } => Some(Self::MessageDialog {
                title,
                message,
                kind,
                buttons,
                request: Some(req),
            }),
            UiPrompt::SelectionList {
                title,
                caption,
                items,
            } => {
                let selected = (!items.is_empty()).then_some(0);
                Some(Self::SelectionList {
                    title,
                    caption,
                    items,
                    selected,
                    request: Some(req),
                })
            }
            UiPrompt::ReadClipboard => Some(Self::Clipboard {
                buffer: String::new(),
                focused: false,
                request: Some(req),
            }),
            UiPrompt::WriteClipboard(_) => None,
        }
    }

    fn answer(mut self, answer: UiAnswer) {
        if let Some(req) = self.take_request() {
            req.answer(answer);
        }
    }

    fn cancel(mut self) {
        if let Some(req) = self.take_request() {
            req.cancel();
        }
    }

    fn take_request(&mut self) -> Option<UiRequest> {
        match self {
            Self::Clipboard { request, .. }
            | Self::InputQuery { request, .. }
            | Self::MessageDialog { request, .. }
            | Self::SelectionList { request, .. } => request.take(),
        }
    }
}

#[derive(Default)]
pub(super) struct ScriptRunner {
    session: Weak<Session>,
    process: Option<Process>,
    writable: bool,
    allow_scripts: bool,
    active: BTreeSet<usize>,
    /// Activation order, so everything can be turned off newest first. May
    /// still list records that are no longer active.
    order: Vec<usize>,
    errors: BTreeMap<usize, String>,
    symbols: BTreeMap<String, u64>,
    pending: Option<PendingScriptJob>,
    /// Toggles started by hotkeys, which also run while the window is hidden.
    background: Arc<Background>,
    live_vm: Option<Arc<PersistentLiveLua>>,
    vm_key_to_index: VmKeyMap,
    session_cancel: Arc<AtomicBool>,
    versions: SharedVersions,
    ui_rx: Option<UiPromptReceiver>,
    active_modal: Option<ActiveUiModal>,
    windows: Windows,
    lua_log: VecDeque<String>,
    timer_error: Option<String>,
    profiler: profiler::ProfilePanel,
    lua_timeout: LuaTimeout,
    pending_pulse: Option<mpsc::Receiver<Result<LivePulseReport>>>,
}

/// Action requested by the Inspector `"Allow scripts"` toggle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HeaderAction {
    None,
    RequestConsent,
    RequestDisallow,
}

/// Progress of turning every active record off.
#[derive(Debug, PartialEq)]
pub(super) enum Stopping {
    Running,
    Done,
    Failed(String),
}

impl Drop for ScriptRunner {
    fn drop(&mut self) {
        self.shutdown_vm();
    }
}

impl ScriptRunner {
    /// Cancel any open Lua modal, abort any in-flight first-toggle startup or
    /// script transaction, close the UI bridge, and shut down the persistent
    /// Lua VM cleanly so paused processes and watchpoints are always restored
    /// and no background worker hangs.
    fn shutdown_vm(&mut self) {
        self.session_cancel.store(true, SeqCst);
        self.session_cancel = Arc::new(AtomicBool::new(false));
        if let Some(modal) = self.active_modal.take() {
            modal.cancel();
        }
        if let Some(rx) = self.ui_rx.take() {
            rx.cancel_all();
        }
        for job in std::mem::take(&mut self.background).close() {
            let translate = |key| job.key_remap.get(&key).copied().unwrap_or(key);
            job.outcome.update_active(&mut self.active, translate);
            if let Some(vm) = job.outcome.started_vm {
                vm.shutdown();
            }
        }
        self.pending = None;
        self.pending_pulse = None;
        self.timer_error = None;
        self.profiler = Default::default();
        self.vm_key_to_index.clear();
        self.symbols.clear();
        if let Some(vm) = self.live_vm.take() {
            vm.shutdown();
        }
    }

    fn push_lua_line(&mut self, line: String) {
        if self.lua_log.len() >= MAX_LUA_LOG_LINES {
            self.lua_log.pop_front();
        }
        self.lua_log.push_back(line);
    }

    fn push_lua_output(&mut self, lines: Vec<String>) {
        for line in lines {
            self.push_lua_line(line);
        }
    }

    /// Synchronize with the scanner's live session.
    /// Any session change (disconnect, process switch, read-only downgrade, or
    /// re-attach) resets `allow_scripts` to `false`, shuts down any persistent
    /// Lua VM, closes active Lua modals, and clears active/error state.
    pub(super) fn bind(&mut self, session: Option<&Arc<Session>>) {
        let next = session.map(Arc::downgrade).unwrap_or_default();
        let dangling_reset = session.is_none()
            && (self.process.is_some()
                || self.writable
                || self.allow_scripts
                || !self.active.is_empty()
                || !self.symbols.is_empty()
                || self.pending.is_some()
                || self.live_vm.is_some()
                || self.active_modal.is_some()
                || self.ui_rx.is_some());
        if !self.session.ptr_eq(&next) || dangling_reset {
            self.shutdown_vm();
            // An exited game took the effects of its scripts with it.
            let effects_remain =
                !self.active.is_empty() && self.process.as_ref().is_some_and(|p| p.check().is_ok());
            self.session = next;
            self.process = session.map(|s| s.process().clone());
            self.writable = session.is_some_and(|s| s.is_writable());
            self.allow_scripts = false;
            self.versions = Default::default();
            self.errors.clear();
            self.lua_log.clear();
            if effects_remain {
                self.abandon_active();
            }
            self.active.clear();
        }
    }

    pub(super) fn set_lua_timeout(&mut self, timeout: LuaTimeout) {
        if self.lua_timeout != timeout {
            self.lua_timeout = timeout;
            if let Some(vm) = &self.live_vm {
                // A disconnected worker needs no update.
                let _ = vm.set_command_timeout(timeout.duration());
            }
        }
    }

    pub(super) fn background(&self) -> &Arc<Background> {
        &self.background
    }

    /// Let hotkeys toggle scripts from the current state until the window
    /// changes it. Call after [`Self::poll`] on every frame with hotkeys on.
    pub(super) fn publish_to_hotkeys(&self, table: &Table) {
        if !table
            .entries
            .iter()
            .enumerate()
            .any(|(i, e)| !e.hotkeys().is_empty() && is_toggleable(table, i))
        {
            return;
        }
        let ready = match self.session.upgrade() {
            Some(session) if self.can_execute() => Ok(self.ready(session)),
            _ if self.modal_open() => Err(tr("Script execution in progress")),
            _ => Err(self.disabled_hint()),
        };
        self.background.publish(table, ready);
    }

    fn ready(&self, session: Arc<Session>) -> background::Ready {
        background::Ready {
            session,
            active: self.active.clone(),
            symbols: self.symbols.clone(),
            vm: self.live_vm.clone(),
            vm_map: self.vm_key_to_index.clone(),
            cancel: Arc::clone(&self.session_cancel),
            versions: Arc::clone(&self.versions),
            profiles: self.profiler.history.clone(),
            lua_timeout: self.lua_timeout.duration(),
        }
    }

    pub(super) fn session(&self) -> Option<Arc<Session>> {
        self.session.upgrade()
    }

    /// A script that was refused since the last call, by any thread.
    pub(super) fn take_refused(&mut self) -> Option<Refused> {
        lock(&self.versions).refused.take()
    }

    /// Stop warning about this script in this session.
    pub(super) fn accept_version(&mut self, script: String) {
        lock(&self.versions).accepted.insert(script);
    }

    pub(super) fn connected(&self) -> bool {
        self.session.upgrade().is_some()
    }

    pub(super) fn writable(&self) -> bool {
        self.session.upgrade().is_some_and(|s| s.is_writable())
    }

    pub(super) fn symbols(&self) -> &BTreeMap<String, u64> {
        &self.symbols
    }

    pub(super) fn allow_scripts(&self) -> bool {
        self.allow_scripts && self.writable()
    }

    pub(super) fn set_allow_scripts(&mut self, allow: bool) {
        let next = allow && self.writable();
        if self.allow_scripts && !next {
            self.shutdown_vm();
            self.errors.clear();
            self.lua_log.clear();
            self.abandon_active();
        }
        self.allow_scripts = next;
    }

    fn abandon_active(&mut self) {
        for key in std::mem::take(&mut self.active) {
            self.errors.insert(
                key,
                tr("Session ended without running [DISABLE]. Script effects may remain.").into(),
            );
        }
    }

    /// Whether leaving now would skip a `[DISABLE]`.
    pub(super) fn engaged(&self) -> bool {
        self.connected() && (!self.active.is_empty() || self.busy())
    }

    fn activated(&mut self, key: usize, at: usize) {
        self.active.insert(key);
        self.order.retain(|&k| k != key);
        self.order.insert(at.min(self.order.len()), key);
    }

    /// Turn active records off, one job at a time. Call every frame with the
    /// same `current` until it returns something other than `Running`.
    pub(super) fn stop_all(
        &mut self,
        ctx: &Context,
        table: &Table,
        current: &mut Option<usize>,
    ) -> Stopping {
        if self.busy() {
            return Stopping::Running;
        }
        if let Some(key) = current.take()
            && self.active.contains(&key)
        {
            let reason = self.errors.get(&key).cloned();
            return Stopping::Failed(reason.unwrap_or_default());
        }
        let newest = self.order.iter().rev().find(|k| self.active.contains(k));
        let Some(key) = newest.or(self.active.last()).copied() else {
            return Stopping::Done;
        };
        let result = match table.entries.iter().position(|e| e.key() == key) {
            Some(index) => self.toggle(ctx, table, index),
            None => Err("Invalid entry"),
        };
        if let Err(reason) = result {
            return Stopping::Failed(tr(reason).into());
        }
        *current = Some(key);
        Stopping::Running
    }

    pub(super) fn can_execute(&self) -> bool {
        self.allow_scripts() && !self.busy() && self.active_modal.is_none()
    }

    pub(super) fn busy(&self) -> bool {
        self.pending.is_some() || self.background.busy()
    }

    pub(super) fn modal_open(&self) -> bool {
        self.active_modal.is_some()
    }

    pub(super) fn active_timers(&self) -> usize {
        self.live_vm.as_ref().map_or(0, |vm| vm.active_timers())
    }

    pub(super) fn is_active(&self, key: usize) -> bool {
        self.active.contains(&key)
    }

    pub(super) fn is_running(&self, key: usize) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|job| job.in_flight.contains(&key))
            || self.background.is_running(key)
    }

    #[cfg(test)]
    pub(super) fn active_count(&self) -> usize {
        self.active.len()
    }

    #[cfg(test)]
    pub(super) fn lua_log(&self) -> &VecDeque<String> {
        &self.lua_log
    }

    pub(super) fn error(&self, key: usize) -> Option<&str> {
        self.errors.get(&key).map(String::as_str)
    }

    pub(super) fn clear_error(&mut self, key: usize) {
        self.errors.remove(&key);
    }

    pub(super) fn disabled_hint(&self) -> &'static str {
        if self.busy() {
            tr("Script execution in progress")
        } else if !self.connected() {
            tr("Connect a process in Scanner first")
        } else if !self.writable() {
            tr("Enable writes on the connected process first")
        } else {
            tr("Enable Allow scripts in the Inspector first")
        }
    }

    /// Drop keys removed by table edits/reorders/undo while preserving stable keys.
    /// If no scripts are active and no job is running, resets an idle VM whose
    /// cached entry table no longer matches the current table.
    pub(super) fn remap(&mut self, table: &Table) {
        let present: BTreeSet<usize> = table.entries.iter().map(Entry::key).collect();
        self.active.retain(|k| present.contains(k));
        self.errors.retain(|k, _| present.contains(k));
        self.vm_key_to_index.retain(|k, _| present.contains(k));
        if self.live_vm.is_some()
            && self.active.is_empty()
            && !self.busy()
            && self.active_timers() == 0
        {
            let matches = self.vm_key_to_index.len() == table.entries.len()
                && table.entries.iter().enumerate().all(|(i, e)| {
                    self.vm_key_to_index
                        .get(&e.key())
                        .is_some_and(|(vm_i, script)| *vm_i == i && *script == e.script)
                });
            if !matches {
                self.shutdown_vm();
            }
        }
    }

    /// Re-key active/error/in-flight/VM state when a table is re-parsed in place
    /// (e.g. `save_copy`), mirroring `Watches::rekey`.
    pub(super) fn rekey(&mut self, old_keys: &[usize], table: &Table) {
        let key_map: BTreeMap<usize, usize> = old_keys
            .iter()
            .copied()
            .zip(table.entries.iter().map(Entry::key))
            .collect();
        if let Some(session) = self.session.upgrade() {
            session.rekey_caves(&key_map);
        }
        self.background.rekey(&key_map);
        self.active = self
            .active
            .iter()
            .filter_map(|k| key_map.get(k).copied())
            .collect();
        self.order = self
            .order
            .iter()
            .filter_map(|k| key_map.get(k).copied())
            .collect();
        self.errors = std::mem::take(&mut self.errors)
            .into_iter()
            .filter_map(|(k, msg)| key_map.get(&k).copied().map(|nk| (nk, msg)))
            .collect();
        self.vm_key_to_index = std::mem::take(&mut self.vm_key_to_index)
            .into_iter()
            .filter_map(|(k, entry)| key_map.get(&k).copied().map(|nk| (nk, entry)))
            .collect();
        if let Some(pending) = &mut self.pending {
            if let Some(&nk) = key_map.get(&pending.root_key) {
                pending.root_key = nk;
            }
            pending.in_flight = pending
                .in_flight
                .iter()
                .filter_map(|k| key_map.get(k).copied())
                .collect();
            for mapped in pending.key_remap.values_mut() {
                if let Some(&nk) = key_map.get(mapped) {
                    *mapped = nk;
                }
            }
        }
    }

    /// Request activation or deactivation of `index` (and any children governed
    /// by `moActivateChildrenAsWell` / `moDeactivateChildrenAsWell`) on a
    /// background worker thread. Rejects without mutating state when
    /// disconnected, read-only, `!allow_scripts`, or already busy.
    pub(super) fn toggle(
        &mut self,
        ctx: &Context,
        table: &Table,
        index: usize,
    ) -> std::result::Result<(), &'static str> {
        let Some(entry) = table.entries.get(index) else {
            return Err("Invalid entry");
        };
        if self.pending.is_some() {
            return Err("Script execution in progress");
        }
        let Some(session) = self.session.upgrade() else {
            return Err("Disconnected");
        };
        if !session.is_writable() {
            return Err("Session is read-only");
        }
        if !self.allow_scripts {
            return Err("Scripts are disabled");
        }
        if !self.background.claim() {
            return Err("Script execution in progress");
        }
        let root_key = entry.key();
        let enable = !self.active.contains(&root_key);
        let mut job = Job::plan(table, index, enable, &self.ready(Arc::clone(&session)));
        if job.steps.is_empty() {
            return Ok(());
        }
        if self.live_vm.is_some() && !job.resolve_slots(&self.vm_key_to_index) {
            if !self.active.is_empty() {
                self.errors.insert(
                    root_key,
                    tr("Table structure changed while scripts are active; deactivate active scripts to reload Lua").into(),
                );
                return Err("Table structure changed while scripts are active");
            }
            self.shutdown_vm();
            // Plan again for the VM this job is about to start.
            job = Job::plan(table, index, enable, &self.ready(session));
        }

        let in_flight: BTreeSet<usize> = job.steps.iter().map(|s| s.key).collect();
        let mut key_remap: BTreeMap<usize, usize> =
            table.entries.iter().map(|e| (e.key(), e.key())).collect();
        for &key in &in_flight {
            key_remap.entry(key).or_insert(key);
            self.errors.remove(&key);
        }

        let needs_vm = job.needs_vm();
        if needs_vm {
            let wake_ctx = ctx.clone();
            let (bridge, rx) = ui_channel(Some(Box::new(move || wake_ctx.request_repaint())));
            self.ui_rx = Some(rx);
            job.start_vm(table, Arc::new(bridge.with_clipboard_confirmation()));
        }

        let (tx, rx) = mpsc::channel();
        let worker_ctx = ctx.clone();
        let spawned = thread::Builder::new()
            .name("script-runner".into())
            .spawn(move || {
                if let Some(outcome) = job.run() {
                    let _ = tx.send(outcome);
                    worker_ctx.request_repaint();
                }
            });

        match spawned {
            Ok(_) => {
                self.pending = Some(PendingScriptJob {
                    root_key,
                    in_flight,
                    key_remap,
                    rx,
                });
                ctx.request_repaint_after(POLL_INTERVAL);
                Ok(())
            }
            Err(err) => {
                if needs_vm {
                    self.ui_rx = None;
                }
                self.errors
                    .insert(root_key, format!("Could not start script worker: {err}"));
                Err("Could not start script worker")
            }
        }
    }

    fn poll_ui_prompts(&mut self, ctx: &Context) {
        while self.active_modal.is_none() {
            let Some(rx) = &self.ui_rx else {
                break;
            };
            match rx.try_recv() {
                Ok(req) => match req.prompt {
                    UiPrompt::WriteClipboard(ref text) => {
                        ctx.copy_text(text.clone());
                        req.answer(UiAnswer::Ack);
                    }
                    _ => {
                        self.active_modal = ActiveUiModal::from_request(req);
                        ctx.request_repaint();
                        break;
                    }
                },
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.ui_rx = None;
                    break;
                }
            }
        }
    }

    /// Poll any in-flight background script job and pump real-time Lua timers
    /// without blocking the GUI thread. Returns `true` when state changed so
    /// callers can refresh watches and visible memory.
    pub(super) fn poll(&mut self, ctx: &Context, table: &Table, collapsed: &mut [bool]) -> bool {
        let mut changed = false;
        let mut ran_job = self.pending.is_some();
        if let Some(rx) = self.background.take_ui_rx() {
            self.ui_rx = Some(rx);
        }
        for job in self.background.take_done() {
            self.finish_job(ctx, job.outcome, &job.key_remap, table, collapsed);
            ran_job = true;
            changed = true;
        }
        let mut had_work = self.pending.is_some() || self.pending_pulse.is_some();
        self.poll_ui_prompts(ctx);

        // Drain timer pulses executed autonomously on the worker thread (these
        // keep running even when the GUI window is minimized or covered on X11).
        if let Some(vm) = &self.live_vm {
            let auto_reports = vm.take_auto_timer_reports();
            if !auto_reports.is_empty() {
                had_work = true;
                for report in auto_reports {
                    if let Some(syms) = report.symbols {
                        self.symbols = syms;
                    }
                    self.push_lua_output(report.output);
                    if !report.errors.is_empty() {
                        self.timer_error = Some(report.errors.join("; "));
                        for err in &report.errors {
                            self.push_lua_line(format!("[timer error] {err}"));
                        }
                    }
                    if report.fired > 0 {
                        changed = true;
                    }
                }
                ctx.request_repaint();
            }
        }

        // A pending pulse predates any queued toggle. Apply reports in VM order.
        if let Some(pulse_rx) = &self.pending_pulse {
            match pulse_rx.try_recv() {
                Ok(Ok(report)) => {
                    self.pending_pulse = None;
                    if let Some(syms) = report.symbols {
                        self.symbols = syms;
                    }
                    self.push_lua_output(report.output);
                    if !report.errors.is_empty() {
                        self.timer_error = Some(report.errors.join("; "));
                        for err in &report.errors {
                            self.push_lua_line(format!("[timer error] {err}"));
                        }
                    }
                    if report.fired > 0 {
                        changed = true;
                    }
                    ctx.request_repaint();
                }
                Ok(Err(err)) => {
                    self.pending_pulse = None;
                    self.timer_error = Some(format!("{err:#}"));
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(POLL_INTERVAL);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending_pulse = None;
                }
            }
        }

        if self.pending_pulse.is_none()
            && let Some(job) = &self.pending
        {
            match job.rx.try_recv() {
                Ok(outcome) => {
                    let job = self.pending.take().unwrap();
                    self.finish_job(ctx, outcome, &job.key_remap, table, collapsed);
                    changed = true;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(POLL_INTERVAL);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    let job = self.pending.take().unwrap();
                    self.errors.insert(
                        job.root_key,
                        tr("Script worker stopped unexpectedly").into(),
                    );
                    ctx.request_repaint();
                    changed = true;
                }
            }
        }

        // A request or autonomous timer can change other records, or even turn
        // itself off. Reconcile whenever no desktop command is in flight.
        let _ = had_work;
        if self.pending.is_none()
            && self.pending_pulse.is_none()
            && !self.background.running()
            && let Some(vm) = &self.live_vm
        {
            let mut updates = self.background.take_changes();
            updates.extend(vm.take_entry_changes());
            if !updates.is_empty() {
                for (idx, entry) in table.entries.iter().enumerate() {
                    let key = entry.key();
                    let Some((slot, _)) = self.vm_key_to_index.get(&key) else {
                        continue;
                    };
                    let Some(&active) = updates.get(slot) else {
                        continue;
                    };
                    if !is_toggleable(table, idx) || self.active.contains(&key) == active {
                        continue;
                    }
                    if active {
                        // A record enabled by a script was ready before it.
                        let last = self.order.len();
                        self.activated(
                            key,
                            if ran_job {
                                last.saturating_sub(1)
                            } else {
                                last
                            },
                        );
                    } else {
                        self.active.remove(&key);
                    }
                    apply_fold_options(table, collapsed, idx, active);
                    changed = true;
                }
            }
        }

        changed
    }

    /// Show the windows that scripts created with `createForm`.
    pub(super) fn draw_windows(&mut self, ctx: &Context) {
        let host = self.ui_rx.as_ref().map(|rx| Arc::clone(rx.forms()));
        self.windows.draw(ctx, host.as_ref());
    }

    /// Render any active interactive Lua modal (`inputQuery`, `messageDialog`,
    /// `showSelectionList`) centered within the viewport (fits `760×480`).
    pub(super) fn draw_dialogs(&mut self, ctx: &Context) {
        self.poll_ui_prompts(ctx);
        let Some(modal) = &mut self.active_modal else {
            return;
        };

        let mut finish: Option<Option<UiAnswer>> = None;
        let escape = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));

        match modal {
            ActiveUiModal::Clipboard {
                buffer, focused, ..
            } => {
                egui::Window::new(tr("Share text with Lua"))
                    .id(egui::Id::new("lua-clipboard-modal"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .max_width(420.0)
                    .show(ctx, |ui| {
                        ui.label(tr(
                            "Paste only the text you want to share with this script.",
                        ));
                        let text_id = ui.make_persistent_id("lua-clipboard-text");
                        if !*focused {
                            // Do not share undo history across prompts or sessions.
                            TextEdit::store_state(ctx, text_id, Default::default());
                        }
                        let resp = ScrollArea::vertical()
                            .max_height(140.0)
                            .show(ui, |ui| {
                                ui.add(
                                    TextEdit::multiline(buffer)
                                        .id(text_id)
                                        .desired_width(360.0)
                                        .desired_rows(4),
                                )
                            })
                            .inner;
                        if !*focused {
                            resp.request_focus();
                            *focused = true;
                        }
                        let too_long = buffer.len() > 1024 * 1024;
                        if too_long {
                            ui.colored_label(AMBER, tr("Text exceeds 1 MiB"));
                        }
                        ui.horizontal(|ui| {
                            if ui.button(tr("Paste")).clicked() {
                                resp.request_focus();
                                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                            }
                            if ui
                                .add_enabled(!too_long, Button::new(tr("Share")))
                                .clicked()
                            {
                                finish = Some(Some(UiAnswer::Clipboard(std::mem::take(buffer))));
                            }
                            if ui.button(tr("Cancel")).clicked() || escape {
                                finish = Some(Some(UiAnswer::Clipboard(String::new())));
                            }
                        });
                    });
            }
            ActiveUiModal::InputQuery {
                caption,
                prompt,
                buffer,
                focused,
                ..
            } => {
                let title = truncate_modal_title(caption, tr("Script input"));
                egui::Window::new(title)
                    .id(egui::Id::new("lua-input-query-modal"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .max_width(420.0)
                    .max_height(340.0)
                    .show(ctx, |ui| {
                        if !prompt.is_empty() {
                            ScrollArea::vertical()
                                .id_salt("lua-input-prompt-scroll")
                                .max_height(140.0)
                                .show(ui, |ui| {
                                    ui.label(prompt.as_str());
                                });
                            ui.add_space(4.0);
                        }
                        let resp = ui.add(TextEdit::singleline(buffer).desired_width(360.0));
                        if !*focused {
                            focus_text(&resp, buffer);
                            *focused = true;
                        }
                        let enter = ui.input(|i| i.key_pressed(Key::Enter));
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if primary(ui, tr("OK")).clicked() || enter {
                                finish = Some(Some(UiAnswer::Input(Some(buffer.clone()))));
                            }
                            if ui.button(tr("Cancel")).clicked() || escape {
                                finish = Some(Some(UiAnswer::Input(None)));
                            }
                        });
                    });
            }
            ActiveUiModal::MessageDialog {
                title,
                message,
                kind,
                buttons,
                ..
            } => {
                let fallback = match *kind {
                    0 => tr("Warning"),
                    1 => tr("Error"),
                    3 => tr("Confirm"),
                    _ => tr("Script message"),
                };
                let heading = truncate_modal_title(title, fallback);
                egui::Window::new(heading)
                    .id(egui::Id::new("lua-message-dialog-modal"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .max_width(420.0)
                    .max_height(340.0)
                    .show(ctx, |ui| {
                        ScrollArea::vertical()
                            .id_salt("lua-msg-scroll")
                            .max_height(190.0)
                            .show(ui, |ui| {
                                ui.label(message.as_str());
                            });
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            for (i, btn_name) in buttons.iter().enumerate() {
                                let label = message_button_label(btn_name);
                                let clicked = if i == 0 {
                                    primary(ui, label).clicked()
                                } else {
                                    ui.button(label).clicked()
                                };
                                if clicked {
                                    finish = Some(Some(UiAnswer::Message(Some(btn_name.clone()))));
                                }
                            }
                        });
                        if escape && finish.is_none() {
                            finish = Some(Some(UiAnswer::Message(None)));
                        }
                    });
            }
            ActiveUiModal::SelectionList {
                title,
                caption,
                items,
                selected,
                ..
            } => {
                let heading = truncate_modal_title(title, tr("Select item"));
                egui::Window::new(heading)
                    .id(egui::Id::new("lua-selection-list-modal"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .max_width(420.0)
                    .max_height(360.0)
                    .show(ctx, |ui| {
                        if !caption.is_empty() {
                            ScrollArea::vertical()
                                .id_salt("lua-sel-caption-scroll")
                                .max_height(70.0)
                                .show(ui, |ui| {
                                    ui.label(caption.as_str());
                                });
                            ui.add_space(4.0);
                        }
                        ScrollArea::vertical()
                            .id_salt("lua-selection-scroll")
                            .max_height(170.0)
                            .show(ui, |ui| {
                                if items.is_empty() {
                                    ui.colored_label(MUTED, tr("No items to select."));
                                }
                                for (idx, item) in items.iter().enumerate() {
                                    let is_sel = *selected == Some(idx);
                                    let resp = ui.selectable_label(is_sel, item.as_str());
                                    if resp.clicked() {
                                        *selected = Some(idx);
                                    }
                                    if resp.double_clicked() {
                                        *selected = Some(idx);
                                        finish = Some(Some(UiAnswer::Selection(Some(idx))));
                                    }
                                }
                            });
                        let enter = selected.is_some() && ui.input(|i| i.key_pressed(Key::Enter));
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let ok_btn = ui.add_enabled(
                                selected.is_some(),
                                Button::new(RichText::new(tr("OK")).strong()),
                            );
                            if ok_btn.clicked() || enter {
                                finish = Some(Some(UiAnswer::Selection(*selected)));
                            }
                            if ui.button(tr("Cancel")).clicked() || escape {
                                finish = Some(Some(UiAnswer::Selection(None)));
                            }
                        });
                    });
            }
        }

        if let Some(choice) = finish
            && let Some(modal) = self.active_modal.take()
        {
            match choice {
                Some(ans) => modal.answer(ans),
                None => modal.cancel(),
            }
            ctx.request_repaint();
        }
    }

    fn finish_job(
        &mut self,
        ctx: &Context,
        mut outcome: ScriptJobOutcome,
        key_remap: &BTreeMap<usize, usize>,
        table: &Table,
        collapsed: &mut [bool],
    ) {
        if let Some(vm) = outcome.started_vm.take() {
            // Preferences can change while the initial job runs.
            let _ = vm.set_command_timeout(self.lua_timeout.duration());
            pump_timers(&vm, Some(ctx));
            self.live_vm = Some(vm);
            if let Some(raw_map) = outcome.started_vm_map.take() {
                self.vm_key_to_index = raw_map
                    .into_iter()
                    .map(|(k, v)| (key_remap.get(&k).copied().unwrap_or(k), v))
                    .collect();
            }
        }
        let lines = std::mem::take(&mut outcome.output);
        self.push_lua_output(lines);
        self.apply_outcome(outcome, key_remap, table, collapsed);
        ctx.request_repaint();
    }

    fn apply_outcome(
        &mut self,
        outcome: ScriptJobOutcome,
        key_remap: &BTreeMap<usize, usize>,
        table: &Table,
        collapsed: &mut [bool],
    ) {
        self.symbols = outcome.symbols;
        let translate = |k: usize| key_remap.get(&k).copied().unwrap_or(k);
        let index_by_key: BTreeMap<usize, usize> = table
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.key(), i))
            .collect();

        for raw_key in outcome.cleared_keys {
            let key = translate(raw_key);
            self.active.remove(&key);
            if let Some(&idx) = index_by_key.get(&key) {
                apply_fold_options(table, collapsed, idx, false);
            }
        }

        for raw_key in outcome.committed_keys {
            let key = translate(raw_key);
            if outcome.enable {
                self.activated(key, usize::MAX);
            } else {
                self.active.remove(&key);
            }
            self.errors.remove(&key);
            if let Some(&idx) = index_by_key.get(&key) {
                apply_fold_options(table, collapsed, idx, outcome.enable);
            }
        }

        for (raw_key, msg) in outcome.errors {
            let key = translate(raw_key);
            // Hotkey jobs run on threads that do not know the UI language.
            self.errors.insert(key, tr(&msg).into());
        }
    }

    /// Inspector header opt-in toggle (`"Allow scripts"` / `"Consenti script"`).
    /// Returns [`HeaderAction::RequestConsent`] when toggled on a read-only
    /// session, or [`HeaderAction::RequestDisallow`] when turning scripts off
    /// so the app can settle any still-active scripts first.
    pub(super) fn header_controls(&mut self, ui: &mut Ui) -> HeaderAction {
        if !self.connected() {
            return HeaderAction::None;
        }
        let writable = self.writable();
        let mut action = HeaderAction::None;
        ui.horizontal_wrapped(|ui| {
            let mut allow = self.allow_scripts && writable;
            let checkbox_enabled = !self.busy() || self.active_modal.is_some();
            let resp = ui
                .add_enabled(
                    checkbox_enabled,
                    egui::Checkbox::new(&mut allow, tr("Allow scripts")),
                )
                .on_hover_text(if writable {
                    tr("Allow executing Auto Assembler and Lua scripts on the connected process")
                } else {
                    tr("Click to enable writes and allow scripts on the connected process")
                })
                .on_disabled_hover_text(tr("Script execution in progress"));
            if resp.changed() {
                if writable {
                    if allow {
                        self.set_allow_scripts(true);
                    } else {
                        action = HeaderAction::RequestDisallow;
                    }
                } else {
                    action = HeaderAction::RequestConsent;
                }
            }
            if !writable {
                ui.colored_label(MUTED, tr("Read-only session"));
            } else if self.busy() {
                ui.spinner();
                ui.colored_label(AMBER, tr("Running script…"));
            } else if self.allow_scripts {
                ui.colored_label(AMBER, tr("Scripts enabled"));
                let timers = self.active_timers();
                if timers > 0 {
                    let badge = if timers == 1 {
                        tr("1 timer").to_owned()
                    } else {
                        localized_format!("{timers} timers", "{timers} timer")
                    };
                    ui.colored_label(ACCENT, badge);
                }
            }
        });
        action
    }

    /// Inspector live Lua output log and timer error banner.
    pub(super) fn output_controls(&mut self, ui: &mut Ui) {
        let mut shown = false;
        if let Some(err) = self.timer_error.as_deref() {
            shown = true;
            if error_banner(ui, tr("Timer error"), err) {
                self.timer_error = None;
            }
        }
        if !self.profiler.history.is_empty() {
            shown = true;
            self.profiler.show(ui);
        }
        if !self.lua_log.is_empty() {
            shown = true;
            ui.horizontal(|ui| {
                ui.strong(tr("Lua output"));
                let timers = self.active_timers();
                if timers > 0 {
                    let badge = if timers == 1 {
                        tr("1 timer").to_owned()
                    } else {
                        localized_format!("{timers} timers", "{timers} timer")
                    };
                    ui.colored_label(ACCENT, badge);
                }
                if ui.small_button(tr("Clear")).clicked() {
                    self.lua_log.clear();
                }
            });
            ScrollArea::vertical()
                .id_salt("lua-output-log")
                .max_height(84.0)
                .show(ui, |ui| {
                    for line in &self.lua_log {
                        ui.monospace(line);
                    }
                });
        }
        if shown {
            ui.separator();
        }
    }

    /// Per-entry activation button, group flag summary, and full error banner in Inspector.
    /// Returns `true` when the user clicked Activate while disconnected, read-only, or
    /// without `allow_scripts` so the caller can guide them through process selection or consent.
    pub(super) fn entry_controls(&mut self, ui: &mut Ui, table: &Table, index: usize) -> bool {
        if !is_toggleable(table, index) {
            return false;
        }
        let entry = &table.entries[index];
        let key = entry.key();
        let active = self.is_active(key);
        let running = self.is_running(key);
        let can_toggle = self.can_execute();
        let clickable = !self.busy() && !self.modal_open();
        let mut needs_consent = false;

        ui.horizontal_wrapped(|ui| {
            let label = if running {
                tr("Running…")
            } else if active {
                tr("Deactivate")
            } else {
                tr("Activate")
            };
            let hover = if active {
                tr("Deactivate script")
            } else if can_toggle {
                tr("Activate script")
            } else if !self.connected() {
                tr("Click to select a process and activate")
            } else {
                tr("Click to enable scripts and activate")
            };
            let btn = ui
                .add_enabled(clickable, Button::new(label))
                .on_hover_text(hover)
                .on_disabled_hover_text(self.disabled_hint());
            if btn.clicked() {
                if can_toggle {
                    let _ = self.toggle(ui.ctx(), table, index);
                } else {
                    needs_consent = true;
                }
            }
            if running {
                ui.spinner();
            } else if active {
                ui.colored_label(ACCENT, tr("Active"));
            }
        });

        let opts = entry.options();
        let badges = option_badges(opts);
        if !badges.is_empty() {
            ui.colored_label(MUTED, badges.join(" · "));
        }

        if let Some(err) = self.errors.get(&key)
            && error_banner(ui, tr("Script error"), err)
        {
            self.clear_error(key);
        }
        needs_consent
    }

    /// Compact bottom status bar summary.
    pub(super) fn status(&self, ui: &mut Ui) {
        if self.busy() {
            ui.colored_label(AMBER, tr("Running script…"));
        } else if !self.active.is_empty() {
            let n = self.active.len();
            let text = if n == 1 {
                tr("1 script active").to_owned()
            } else {
                localized_format!("{n} scripts active", "{n} script attivi")
            };
            ui.colored_label(ACCENT, text);
        }
        let timers = self.active_timers();
        if timers > 0 {
            let badge = if timers == 1 {
                tr("1 timer").to_owned()
            } else {
                localized_format!("{timers} timers", "{timers} timer")
            };
            ui.colored_label(AMBER, badge);
        }
    }
}

fn truncate_modal_title(raw: &str, fallback: &str) -> String {
    let first_line = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if first_line.is_empty() {
        return fallback.to_owned();
    }
    let mut chars = first_line.chars();
    let prefix: String = chars.by_ref().take(80).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

fn message_button_label(name: &str) -> &'static str {
    match name {
        "ok" => tr("OK"),
        "cancel" => tr("Cancel"),
        "yes" => tr("Yes"),
        "no" => tr("No"),
        "abort" => tr("Abort"),
        "retry" => tr("Retry"),
        "ignore" => tr("Ignore"),
        "all" => tr("All"),
        "notoall" => tr("No to all"),
        "yestoall" => tr("Yes to all"),
        "help" => tr("Help"),
        "close" => tr("Close"),
        _ => tr("OK"),
    }
}

fn option_badges(opts: EntryOptions) -> Vec<&'static str> {
    let mut out = Vec::new();
    if opts.activate_children {
        out.push(tr("Activates children"));
    }
    if opts.deactivate_children {
        out.push(tr("Deactivates children"));
    }
    if opts.always_hide_children {
        out.push(tr("Always hides children"));
    } else if opts.hide_children {
        out.push(tr("Hides children when inactive"));
    }
    out
}

/// Apply `moHideChildren` and `moAlwaysHideChildren` fold state for `index`.
pub(super) fn apply_fold_options(
    table: &Table,
    collapsed: &mut [bool],
    index: usize,
    active: bool,
) {
    let Some(entry) = table.entries.get(index) else {
        return;
    };
    let opts = entry.options();
    let Some(slot) = collapsed.get_mut(index) else {
        return;
    };
    if opts.always_hide_children {
        *slot = true;
    } else if opts.hide_children {
        *slot = !active;
    }
}

/// Build the ordered activation sequence (pre-order) honoring `moActivateChildrenAsWell`.
fn plan_activate_steps(table: &Table, active: &BTreeSet<usize>, root: usize) -> Vec<Step> {
    let mut out = Vec::new();
    let mut visited = BTreeSet::new();
    collect_activate_steps(table, active, root, &mut out, &mut visited);
    out
}

fn collect_activate_steps(
    table: &Table,
    active: &BTreeSet<usize>,
    index: usize,
    out: &mut Vec<Step>,
    visited: &mut BTreeSet<usize>,
) {
    if !visited.insert(index) {
        return;
    }
    let entry = &table.entries[index];
    if !active.contains(&entry.key()) {
        out.push(Step::from_entry(index, entry));
    }
    if entry.options().activate_children {
        for (child_idx, child) in table
            .entries
            .iter()
            .enumerate()
            .take(entry.end)
            .skip(index + 1)
        {
            if child.parent == Some(index) && is_toggleable(table, child_idx) {
                collect_activate_steps(table, active, child_idx, out, visited);
            }
        }
    }
}

/// Build the reverse deactivation sequence (reverse post-order) honoring `moDeactivateChildrenAsWell`.
fn plan_deactivate_steps(table: &Table, active: &BTreeSet<usize>, root: usize) -> Vec<Step> {
    let mut out = Vec::new();
    let mut visited = BTreeSet::new();
    collect_deactivate_steps(table, active, root, &mut out, &mut visited);
    out
}

fn collect_deactivate_steps(
    table: &Table,
    active: &BTreeSet<usize>,
    index: usize,
    out: &mut Vec<Step>,
    visited: &mut BTreeSet<usize>,
) {
    if !visited.insert(index) {
        return;
    }
    let entry = &table.entries[index];
    if entry.options().deactivate_children {
        let direct_children: Vec<usize> = table
            .entries
            .iter()
            .enumerate()
            .take(entry.end)
            .skip(index + 1)
            .filter(|(_, child)| child.parent == Some(index))
            .map(|(i, _)| i)
            .collect();
        for child_idx in direct_children.into_iter().rev() {
            if is_toggleable(table, child_idx) && active.contains(&table.entries[child_idx].key()) {
                collect_deactivate_steps(table, active, child_idx, out, visited);
            }
        }
    }
    if active.contains(&entry.key()) {
        out.push(Step::from_entry(index, entry));
    }
}

/// Execute a planned sequence of activations or deactivations.
/// On `[ENABLE]` failure at any step, automatically rolls back (runs `[DISABLE]`
/// in reverse order) on every entry activated earlier in the same transaction.
fn execute_transaction<F>(
    root_key: usize,
    enable: bool,
    steps: &[Step],
    mut symbols: BTreeMap<String, u64>,
    mut run_step: F,
) -> ScriptJobOutcome
where
    F: FnMut(&Step, bool, &mut BTreeMap<String, u64>) -> Result<()>,
{
    if enable {
        let mut activated: Vec<&Step> = Vec::with_capacity(steps.len());
        for step in steps {
            let step_result = if step.script.is_some() {
                run_step(step, true, &mut symbols)
            } else {
                Ok(())
            };
            match step_result {
                Ok(()) => activated.push(step),
                Err(err) => {
                    let primary = format!("{err:#}");
                    let mut rollback_notes = Vec::new();
                    let mut cleared_keys = Vec::new();
                    for prev in activated.iter().rev() {
                        if prev.script.is_some()
                            && let Err(rb_err) = run_step(prev, false, &mut symbols)
                        {
                            rollback_notes.push(format!(
                                "rollback of '{}' failed: {rb_err:#}",
                                prev.description
                            ));
                        }
                        cleared_keys.push(prev.key);
                    }
                    let mut detail = primary;
                    if !rollback_notes.is_empty() {
                        detail.push_str(" (");
                        detail.push_str(&rollback_notes.join("; "));
                        detail.push(')');
                    }
                    let mut errors = vec![(step.key, detail.clone())];
                    if step.key != root_key {
                        errors.push((root_key, format!("{}: {detail}", step.description)));
                    }
                    return ScriptJobOutcome {
                        enable: true,
                        committed_keys: Vec::new(),
                        cleared_keys,
                        errors,
                        symbols,
                        started_vm: None,
                        started_vm_map: None,
                        output: Vec::new(),
                    };
                }
            }
        }
        ScriptJobOutcome {
            enable: true,
            committed_keys: activated.into_iter().map(|s| s.key).collect(),
            cleared_keys: Vec::new(),
            errors: Vec::new(),
            symbols,
            started_vm: None,
            started_vm_map: None,
            output: Vec::new(),
        }
    } else {
        let mut deactivated: Vec<usize> = Vec::with_capacity(steps.len());
        for step in steps {
            let step_result = if step.script.is_some() {
                run_step(step, false, &mut symbols)
            } else {
                Ok(())
            };
            match step_result {
                Ok(()) => deactivated.push(step.key),
                Err(err) => {
                    let detail = format!("{err:#}");
                    let mut errors = vec![(step.key, detail.clone())];
                    if step.key != root_key {
                        errors.push((root_key, format!("{}: {detail}", step.description)));
                    }
                    return ScriptJobOutcome {
                        enable: false,
                        committed_keys: deactivated,
                        cleared_keys: Vec::new(),
                        errors,
                        symbols,
                        started_vm: None,
                        started_vm_map: None,
                        output: Vec::new(),
                    };
                }
            }
        }
        ScriptJobOutcome {
            enable: false,
            committed_keys: deactivated,
            cleared_keys: Vec::new(),
            errors: Vec::new(),
            symbols,
            started_vm: None,
            started_vm_map: None,
            output: Vec::new(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_live_step(
    session: &Arc<Session>,
    vm: &mut Option<Arc<PersistentLiveLua>>,
    started_vm: &mut Option<Arc<PersistentLiveLua>>,
    table_snapshot: &mut Option<Table>,
    ui_bridge: &mut Option<Arc<dyn UiBridge>>,
    cancel_flag: &Arc<AtomicBool>,
    table_has_lua: bool,
    step: &Step,
    enable: bool,
    symbols: &mut BTreeMap<String, u64>,
    lua_output: &mut Vec<String>,
    profiles: &cheat_star::lua::LuaProfiles,
    lua_timeout: Duration,
) -> Result<()> {
    let Some(script) = step.script.as_deref() else {
        return Ok(());
    };
    ensure!(!cancel_flag.load(SeqCst), "Script execution cancelled");
    ensure!(
        session.is_writable(),
        cheat_star::scan::AccessError::ReadOnly
    );
    if !Script::has_lua(script) && !table_has_lua {
        let before_keys: BTreeSet<String> =
            symbols.keys().map(|k| k.to_ascii_lowercase()).collect();
        run_aa_record_session(
            session,
            step.key,
            script,
            enable,
            WritePolicy::CodePatch,
            symbols,
        )?;
        if let Some(live_vm) = vm.as_ref() {
            let after_keys: BTreeSet<String> =
                symbols.keys().map(|k| k.to_ascii_lowercase()).collect();
            let removed: Vec<String> = before_keys.difference(&after_keys).cloned().collect();
            live_vm.sync_symbol_changes(symbols, &removed)?;
        }
        Ok(())
    } else {
        if vm.is_none() {
            let table = table_snapshot
                .take()
                .context("Missing table snapshot for persistent Lua VM")?;
            let live = PersistentLiveLua::start_profiled(
                table,
                Arc::clone(session),
                WritePolicy::CodePatch,
                lua_timeout,
                ui_bridge.take(),
                Some(Arc::clone(cancel_flag)),
                profiles.clone(),
            )?;
            lua_output.extend(live.init_output().iter().cloned());
            for (k, &v) in live.init_symbols() {
                symbols.entry(k.clone()).or_insert(v);
            }
            let arc = Arc::new(live);
            *started_vm = Some(Arc::clone(&arc));
            *vm = Some(arc);
        }
        ensure!(!cancel_flag.load(SeqCst), "Script execution cancelled");
        let live_vm = vm.as_ref().expect("persistent Lua VM initialized");
        let report = live_vm.execute_entry(step.vm_index, enable, symbols)?;
        lua_output.extend(report.output);
        *symbols = report.symbols;
        if let Some(err) = report.error {
            anyhow::bail!("{err}");
        }
        Ok(())
    }
}

/// Row-level text color helper exposed for `editor.rs` without duplicating style constants.
pub(super) fn row_toggle_style(
    active: bool,
    running: bool,
    has_error: bool,
    can_toggle: bool,
) -> (&'static str, Color32) {
    if running {
        ("…", AMBER)
    } else if active {
        ("[x]", ACCENT)
    } else if has_error {
        ("[ ]", Color32::LIGHT_RED)
    } else if can_toggle {
        ("[ ]", TEXT)
    } else {
        ("[ ]", MUTED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::tests::{click, frame, label};
    use crate::desktop::{App, Editor, style};
    use std::time::Instant;

    #[test]
    fn native_profile_copies_while_collapsed_and_expands_in_narrow_panel() {
        use crate::desktop::i18n::{self, Language};
        use egui::{Event, OutputCommand, Pos2, RawInput, Rect, vec2};

        let message = "Lua wall time limit exceeded · [ENABLE] #73@2 · elapsed 5001 ms · limit 5000 ms\nstack traceback:\n\tEnable:2\nNative APIs (calls | total ms | max ms)\nliveSleep | 3 | 4999.123 | 2000.000";
        let ctx = Context::default();
        style(&ctx);
        let draw = |events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(330., 480.))),
                predicted_dt: 0.1,
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                i18n::with_language(Language::Italian, || {
                    error_banner(ui, "Errore script", message);
                });
            });
            output.textures_delta.clear();
            output
        };
        let press = |text| {
            let pos = label(&draw(vec![]), text).unwrap_or_else(|| panic!("missing {text}"));
            let pointer = |pressed| {
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            draw(pointer(true));
            draw(pointer(false))
        };
        let row = "liveSleep | 3 | 4999.123 | 2000.000";
        assert!(label(&draw(vec![]), row).is_none());
        let copied = press("Copia errore");
        assert!(copied.platform_output.commands.iter().any(|c| matches!(c,
            OutputCommand::CopyText(t) if t.contains("Enable:2") && t.contains("API native (chiamate") && t.ends_with(row)
        )));
        press("Tempi API native");
        draw(vec![]);
        assert!(label(&draw(vec![]), row).is_some());
    }

    fn sample_script_table() -> Table {
        Table::parse(
            r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"God Mode"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript>[ENABLE]
nop
[DISABLE]
nop
</AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
                .into(),
        )
        .unwrap()
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn lua_state_follows_nested_toggles_timers_and_consent_changes() {
        use cheat_star::scan::Launched;
        use std::process::Command;

        let child = Launched::spawn(Command::new("sleep").arg("15")).unwrap();
        let session = Arc::new(child.attach_writable().unwrap());
        let ctx = Context::default();
        let table = Table::parse(r#"<CheatTable>
<LuaScript><![CDATA[
function onMemRecPostExecute(r,on,ok)
    if r.ID == 3 and on and not failed then failed=true; error('post failed') end
end
]]></LuaScript>
<CheatEntries>
<CheatEntry><ID>1</ID><Description>"A"</Description><VariableType>Auto Assembler Script</VariableType>
<AssemblerScript><![CDATA[{$lua}
[ENABLE]
print('start')
getAddressList().getMemoryRecordByID(2).Active = true
createTimer(15, function() getAddressList().getMemoryRecordByID(1).Active = false end)
[DISABLE]
print('stop')
]]></AssemblerScript></CheatEntry>
<CheatEntry><ID>2</ID><Description>"B"</Description><VariableType>Auto Assembler Script</VariableType>
<AssemblerScript><![CDATA[{$lua}
[ENABLE]
assert(not initialized)
initialized = true
print('B on')
[DISABLE]
print('B off')
]]></AssemblerScript></CheatEntry>
<CheatEntry><ID>3</ID><Description>"C"</Description><VariableType>Auto Assembler Script</VariableType>
<AssemblerScript><![CDATA[{$lua}
[ENABLE]
print('C on')
[DISABLE]
]]></AssemblerScript></CheatEntry></CheatEntries></CheatTable>"#.into()).unwrap();
        let a = table.entries[0].key();
        let b = table.entries[1].key();
        let c = table.entries[2].key();
        let mut runner = ScriptRunner::default();
        runner.bind(Some(&session));
        runner.set_allow_scripts(true);
        let wait = |runner: &mut ScriptRunner| {
            let deadline = Instant::now() + Duration::from_secs(3);
            while runner.busy()
                || runner.pending_pulse.is_some()
                || runner.active_timers() > 0
                || runner
                    .live_vm
                    .as_ref()
                    .is_some_and(|vm| vm.auto_pulse_pending())
            {
                assert!(Instant::now() < deadline, "script or timer did not finish");
                runner.poll(&ctx, &table, &mut [false; 3]);
                thread::sleep(Duration::from_millis(3));
            }
            runner.poll(&ctx, &table, &mut [false; 3]);
        };
        runner.set_lua_timeout(serde_json::from_str("3").unwrap());
        runner.toggle(&ctx, &table, 0).unwrap();
        wait(&mut runner);
        assert!(!runner.is_active(a));
        assert!(runner.is_active(b));
        assert_eq!(runner.lua_log, ["start", "B on", "stop"]);
        let initial = runner.profiler.history.snapshots();
        assert!(initial.iter().any(|p| p.phase == "initialization"));
        assert!(initial.iter().all(|p| p.timeout_ms == 3000.));
        runner.set_lua_timeout(serde_json::from_str("7").unwrap());
        runner.toggle(&ctx, &table, 0).unwrap();
        wait(&mut runner);
        let updated = runner.profiler.history.snapshots();
        assert_eq!(updated[0].phase, "timers");
        assert_eq!(updated[0].timeout_ms, 7000.);
        assert_eq!(updated[1].timeout_ms, 7000.);
        assert_eq!(runner.lua_log, ["start", "B on", "stop", "start", "stop"]);

        runner.symbols.insert("old".into(), 1);
        runner.set_allow_scripts(false);
        assert!(runner.active.is_empty() && runner.symbols.is_empty() && runner.lua_log.is_empty());
        assert!(runner.error(b).unwrap().contains("[DISABLE]"));
        runner.set_allow_scripts(true);
        runner.toggle(&ctx, &table, 1).unwrap();
        wait(&mut runner);
        assert!(runner.is_active(b));
        assert_eq!(runner.error(b), None);
        assert_eq!(runner.lua_log, ["B on"]);

        runner.toggle(&ctx, &table, 2).unwrap();
        wait(&mut runner);
        assert!(runner.error(c).unwrap().contains("post failed"));
        assert!(!runner.is_active(c));
        runner.toggle(&ctx, &table, 2).unwrap();
        wait(&mut runner);
        assert!(runner.is_active(c));
        assert_eq!(runner.error(c), None);
        assert_eq!(runner.lua_log, ["B on", "C on", "C on"]);
    }

    #[cfg(target_os = "linux")]
    fn app_with_active_scripts(
        scripts: &[&str],
    ) -> (
        cheat_star::scan::Launched,
        Arc<Session>,
        Context,
        crate::desktop::App,
    ) {
        use crate::desktop::{Editor, tests::frame};
        let child =
            cheat_star::scan::Launched::spawn(std::process::Command::new("sleep").arg("20"))
                .unwrap();
        let session = Arc::new(
            child
                .attach_writable_with_policy(WritePolicy::CodePatch)
                .unwrap(),
        );
        let entries: String = scripts
            .iter()
            .enumerate()
            .map(|(i, script)| {
                format!(
                    "<CheatEntry><ID>{i}</ID><Description>\"S{i}\"</Description>\
                     <VariableType>Auto Assembler Script</VariableType>\
                     <AssemblerScript><![CDATA[{script}]]></AssemblerScript></CheatEntry>"
                )
            })
            .collect();
        let xml = format!("<CheatTable><CheatEntries>{entries}</CheatEntries></CheatTable>");
        let ctx = Context::default();
        let mut app = crate::desktop::App::default();
        app.scanner.session = Some(Arc::clone(&session));
        app.doc = Some(Editor::new(Table::parse(xml).unwrap(), None));
        frame(&ctx, &mut app, vec![]);
        app.doc.as_mut().unwrap().scripts.set_allow_scripts(true);
        for index in 0..scripts.len() {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, index).unwrap();
            frames_until(&ctx, &mut app, |app| {
                !app.doc.as_ref().unwrap().scripts.busy()
            });
            let doc = app.doc.as_ref().unwrap();
            let key = doc.table.entries[index].key();
            assert!(doc.scripts.is_active(key), "{:?}", doc.scripts.error(key));
        }
        (child, session, ctx, app)
    }

    #[cfg(target_os = "linux")]
    fn frames_until(
        ctx: &Context,
        app: &mut crate::desktop::App,
        done: impl Fn(&crate::desktop::App) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done(app) {
            assert!(Instant::now() < deadline, "the app did not settle");
            crate::desktop::tests::frame(ctx, app, vec![]);
            thread::sleep(Duration::from_millis(3));
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_repaired_pointer_is_shown_updated_and_undone() {
        use crate::desktop::tests::{click, frame, label};
        use cheat_star::compat::repair::{Certainty, Move, Outcome, TableRepair, ValueRepair};
        let (_child, session, ctx, mut app) = app_with_active_scripts(&[]);
        let module = session.modules().unwrap().remove(0).name;
        let (old, new) = (format!("\"{module}\"+10"), format!("\"{module}\"+20"));
        let source = format!(
            "<CheatTable><CheatEntries><CheatEntry><ID>7</ID><Description>\"Health\"</Description><VariableType>4 Bytes</VariableType><Address>{old}</Address><Offsets><Offset>8</Offset></Offsets></CheatEntry></CheatEntries></CheatTable>"
        );
        let doc = app.doc.as_mut().unwrap();
        doc.table = cheat_star::Table::parse(source).unwrap();
        let value = ValueRepair {
            entry: 0,
            description: "Health".into(),
            outcome: Outcome::Repaired,
            step: Some(Move {
                from: old.clone(),
                to: new.clone(),
                certainty: Certainty::Sure,
                matches: 1,
            }),
            value: Some("1470".into()),
            address: Some(new.clone()),
        };
        doc.repair = Some(crate::desktop::repair::Dialog::Found {
            repair: TableRepair {
                scripts: vec![],
                values: vec![value],
            },
            chosen: BTreeSet::from([0]),
        });
        frame(&ctx, &mut app, vec![]);
        let shown = frame(&ctx, &mut app, vec![]);
        assert!(label(&shown, "Value now: 1470").is_some());
        click(&ctx, &mut app, "Update selected (1)");
        let doc = app.doc.as_mut().unwrap();
        assert_eq!(doc.table.entries[0].address.value, new);
        doc.execute_command(crate::desktop::organize::Command::Undo)
            .unwrap();
        assert_eq!(doc.table.entries[0].address.value, old);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_script_for_another_version_asks_before_it_runs_and_can_be_repaired() {
        use crate::desktop::tests::{click, frame, label};
        let (_child, session, ctx, mut app) = app_with_active_scripts(&[]);
        let module = session.modules().unwrap().remove(0);
        let code = session
            .code_ranges(module.base..module.base + module.size)
            .unwrap()
            .remove(0);
        // A place whose code occurs only once, and a script that is 32 bytes off.
        let bytes = session.read_bytes(code.start, 0x1000).unwrap();
        let mut decoder = iced_x86::Decoder::with_ip(64, &bytes, 0, iced_x86::DecoderOptions::NONE);
        let at =
            std::iter::from_fn(|| decoder.can_decode().then(|| decoder.decode().ip() as usize))
                .filter(|at| (0x200..0xF00).contains(at))
                .find(|&at| {
                    let here = &bytes[at..at + 12];
                    here.iter().collect::<BTreeSet<_>>().len() > 8
                        && bytes.windows(12).filter(|w| *w == here).count() == 1
                        && !here.contains(&0xE8)
                })
                .unwrap();
        let real = code.start + at as u64 - module.base;
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02X} ")).collect::<String>();
        let original = hex(&bytes[at..at + 12]);
        let script = |place: u64| {
            let name = &module.name;
            format!(
                "[ENABLE]\n\"{name}\"+{place:X}:\ndb {original}\n[DISABLE]\n\"{name}\"+{place:X}:\ndb {original}\n"
            )
        };
        let wrong = script(real - 32);
        let doc = app.doc.as_mut().unwrap();
        let index = doc.table.add_script("Cheat".into(), wrong.clone()).unwrap();
        let key = doc.table.entries[index].key();
        let toggle = |app: &mut crate::desktop::App| {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, index).unwrap();
            frames_until(&ctx, app, |app| !app.doc.as_ref().unwrap().scripts.busy());
            frame(&ctx, app, vec![]);
        };
        let active = |app: &crate::desktop::App| app.doc.as_ref().unwrap().scripts.is_active(key);

        // Nothing is written until the user decides.
        let before = session.read_bytes(code.start, 0x1000).unwrap();
        toggle(&mut app);
        assert!(!active(&app));
        assert_eq!(session.read_bytes(code.start, 0x1000).unwrap(), before);
        assert!(
            label(
                &frame(&ctx, &mut app, vec![]),
                "Made for another version of the game?"
            )
            .is_some()
        );

        click(&ctx, &mut app, "Look for the new addresses");
        frames_until(&ctx, &mut app, |app| {
            matches!(
                app.doc.as_ref().unwrap().repair,
                Some(crate::desktop::repair::Dialog::Found { .. })
            )
        });
        frame(&ctx, &mut app, vec![]);
        if let Some(crate::desktop::repair::Dialog::Found { repair, .. }) =
            &app.doc.as_ref().unwrap().repair
        {
            assert_eq!(
                repair.scripts[0].outcome,
                cheat_star::compat::repair::Outcome::Repaired,
                "{repair:?}"
            );
        }
        click(&ctx, &mut app, "Update selected (1)");
        let text = |app: &crate::desktop::App| {
            app.doc.as_ref().unwrap().table.entries[index]
                .script
                .clone()
                .unwrap()
        };
        assert_eq!(text(&app), script(real));
        toggle(&mut app);
        assert!(
            active(&app),
            "{:?}",
            app.doc.as_ref().unwrap().scripts.error(key)
        );
        toggle(&mut app);
        assert!(!active(&app));

        // One undo brings the old script back, and the user can insist on it.
        let doc = app.doc.as_mut().unwrap();
        doc.execute_command(crate::desktop::organize::Command::Undo)
            .unwrap();
        assert_eq!(text(&app), wrong);
        toggle(&mut app);
        assert!(!active(&app));
        click(&ctx, &mut app, "Activate anyway");
        frames_until(&ctx, &mut app, |app| {
            !app.doc.as_ref().unwrap().scripts.busy()
        });
        assert!(active(&app));
    }

    const CAVE: &str = "[ENABLE]\nalloc(newmem, 64)\nnewmem:\n  nop\n[DISABLE]\ndealloc(newmem)\n";
    const STUCK: &str = "[ENABLE]\nalloc(newmem, 64)\n[DISABLE]\ndealloc(typo)\n";

    #[test]
    #[cfg(target_os = "linux")]
    fn leaving_a_table_offers_to_disable_active_scripts() {
        use crate::desktop::{Pending, tests::*};
        let (_child, session, ctx, mut app) = app_with_active_scripts(&[CAVE, CAVE]);
        assert_eq!(session.remote_allocations().len(), 2);

        app.request(Pending::New, &ctx);
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        for text in [
            "Scripts are still active",
            "Disable and continue",
            "Leave active",
        ] {
            assert!(label(&out, text).is_some(), "{text}");
        }
        click(&ctx, &mut app, "Cancel");
        assert!(app.pending.is_none());
        assert_eq!(app.doc.as_ref().unwrap().table.entries.len(), 2);
        assert_eq!(session.remote_allocations().len(), 2);

        app.request(Pending::New, &ctx);
        click(&ctx, &mut app, "Disable and continue");
        frames_until(&ctx, &mut app, |app| app.pending.is_none());
        assert!(session.remote_allocations().is_empty());
        assert!(app.doc.as_ref().unwrap().table.entries.is_empty());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn every_way_out_asks_about_active_scripts() {
        use crate::desktop::{Pending, settings::projects::Change};
        let (_child, _session, ctx, mut app) = app_with_active_scripts(&[CAVE]);
        for action in [
            Pending::Open("other.CT".into()),
            Pending::OpenIn("other.CT".into(), 0),
            Pending::Project(Change::Leave),
            Pending::New,
            Pending::Example,
            Pending::Close,
            Pending::ReadOnly,
            Pending::DisallowScripts,
            Pending::Process(None),
        ] {
            app.request(action, &ctx);
            assert!(app.pending.take().is_some());
        }
        assert!(app.scanner.session.is_some());
        assert!(app.doc.as_ref().unwrap().scripts.engaged());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn unchecking_allow_scripts_prompts_and_disables_before_turning_off() {
        use crate::desktop::tests::*;
        let (_child, session, ctx, mut app) = app_with_active_scripts(&[CAVE]);
        assert!(app.doc.as_ref().unwrap().scripts.allow_scripts());
        assert_eq!(session.remote_allocations().len(), 1);

        // Unchecking "Allow scripts" must prompt rather than abandoning active scripts.
        click(&ctx, &mut app, "Allow scripts");
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Scripts are still active").is_some());
        assert!(app.doc.as_ref().unwrap().scripts.allow_scripts());
        assert_eq!(session.remote_allocations().len(), 1);

        click(&ctx, &mut app, "Disable and continue");
        frames_until(&ctx, &mut app, |app| app.pending.is_none());
        frame(&ctx, &mut app, vec![]);
        assert!(session.remote_allocations().is_empty());
        assert!(!app.doc.as_ref().unwrap().scripts.allow_scripts());
        assert!(!app.doc.as_ref().unwrap().scripts.engaged());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn failed_disable_is_reported_and_leaving_keeps_a_note() {
        use crate::desktop::{Pending, tests::*};
        let (_child, session, ctx, mut app) = app_with_active_scripts(&[STUCK]);
        app.request(Pending::Process(None), &ctx);
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Disable and continue");
        frames_until(&ctx, &mut app, |app| {
            matches!(app.active_scripts, crate::desktop::ActiveScripts::Failed(_))
        });
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "A script could not be disabled.").is_some());
        assert!(app.scanner.session.is_some(), "still connected");

        click(&ctx, &mut app, "Leave active");
        frames_until(&ctx, &mut app, |app| app.pending.is_none());
        frame(&ctx, &mut app, vec![]);
        assert!(app.scanner.session.is_none());
        let doc = app.doc.as_ref().unwrap();
        let note = doc.scripts.error(doc.table.entries[0].key()).unwrap();
        assert!(note.contains("without running [DISABLE]"), "{note}");
        assert_eq!(session.remote_allocations().len(), 1);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn stop_all_runs_newest_first_and_follows_saved_copies() {
        let lua = |name: &str| {
            format!("{{$lua}}\n[ENABLE]\nprint('{name} on')\n[DISABLE]\nprint('{name} off')\n")
        };
        let (_child, session, ctx, mut app) =
            app_with_active_scripts(&[&lua("A"), CAVE, &lua("C")]);
        let doc = app.doc.as_mut().unwrap();
        // Saving a copy parses the table again and gives every record a new key.
        let old: Vec<usize> = doc.table.entries.iter().map(Entry::key).collect();
        let padded = doc
            .table
            .to_xml()
            .unwrap()
            .replace("<CheatTable>", "<CheatTable >");
        doc.table = Table::parse(padded).unwrap();
        doc.scripts.rekey(&old, &doc.table);
        let mut current = None;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(Instant::now() < deadline);
            match doc.scripts.stop_all(&ctx, &doc.table, &mut current) {
                Stopping::Done => break,
                Stopping::Failed(reason) => panic!("{reason}"),
                Stopping::Running => {}
            }
            doc.scripts.poll(&ctx, &doc.table, &mut [false; 3]);
            thread::sleep(Duration::from_millis(3));
        }
        assert_eq!(doc.scripts.lua_log, ["A on", "C on", "C off", "A off"]);
        assert!(session.remote_allocations().is_empty());
    }

    #[test]
    fn opening_table_with_scripts_defaults_safe_and_inactive() {
        let table = sample_script_table();
        let original_xml = table.to_xml().unwrap();
        let editor = Editor::new(table, None);
        assert!(!editor.scripts.allow_scripts());
        assert_eq!(editor.scripts.active_count(), 0);
        assert!(!editor.scripts.is_active(editor.table.entries[0].key()));
        assert!(!editor.scripts.busy());
        assert_eq!(editor.table.to_xml().unwrap(), original_xml);
    }

    #[test]
    fn readonly_or_disallowed_rejects_activation_without_mutating_state() {
        let ctx = Context::default();
        let table = Table::parse(
            r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>10</ID>
      <Description>"Parent"</Description>
      <Options moHideChildren="1" moActivateChildrenAsWell="1"/>
      <GroupHeader>1</GroupHeader>
      <CheatEntries>
        <CheatEntry>
          <ID>11</ID>
          <Description>"Child Script"</Description>
          <VariableType>Auto Assembler Script</VariableType>
          <AssemblerScript>[ENABLE]
[DISABLE]
</AssemblerScript>
        </CheatEntry>
      </CheatEntries>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
                .into(),
        )
        .unwrap();
        let collapsed = table.initial_folds();
        assert_eq!(collapsed, vec![true, false]);

        let mut runner = ScriptRunner::default();
        // 1. Disconnected: rejected.
        assert!(runner.toggle(&ctx, &table, 0).is_err());
        assert_eq!(runner.active_count(), 0);
        assert_eq!(collapsed, vec![true, false]);

        // 2. Live ReadOnly session: set_allow_scripts(true) stays false and toggle rejects.
        #[cfg(target_os = "linux")]
        {
            use cheat_star::scan::Launched;
            use std::process::{Command, Stdio};
            let mut cmd = Command::new("sleep");
            cmd.arg("30").stdin(Stdio::null()).stdout(Stdio::null());
            let launched = Launched::spawn(&mut cmd).unwrap();

            let ro = Arc::new(launched.attach().unwrap());
            runner.bind(Some(&ro));
            assert!(!runner.writable());
            runner.set_allow_scripts(true);
            assert!(!runner.allow_scripts());
            assert!(runner.toggle(&ctx, &table, 0).is_err());
            assert_eq!(runner.active_count(), 0);
            assert_eq!(collapsed, vec![true, false]);

            // 3. ReadWrite session with allow_scripts == false: also rejected!
            let rw = Arc::new(launched.attach_writable().unwrap());
            runner.bind(Some(&rw));
            assert!(runner.writable());
            assert!(!runner.allow_scripts());
            assert!(runner.toggle(&ctx, &table, 0).is_err());
            assert_eq!(runner.active_count(), 0);
            assert_eq!(collapsed, vec![true, false]);

            // 4. Enabling allow_scripts then downgrading back to ReadOnly clears allow_scripts!
            runner.set_allow_scripts(true);
            assert!(runner.allow_scripts());
            runner.bind(Some(&ro));
            assert!(!runner.allow_scripts());
            assert_eq!(runner.active_count(), 0);
        }
    }

    #[test]
    fn hide_children_and_always_hide_children_fold_behavior() {
        let table = Table::parse(
            r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"HideGroup"</Description>
      <Options moHideChildren="1"/>
      <GroupHeader>1</GroupHeader>
      <CheatEntries>
        <CheatEntry>
          <ID>2</ID>
          <Description>"Sub"</Description>
          <VariableType>4 Bytes</VariableType>
          <Address>1000</Address>
        </CheatEntry>
      </CheatEntries>
    </CheatEntry>
    <CheatEntry>
      <ID>3</ID>
      <Description>"AlwaysHiddenGroup"</Description>
      <Options moHideChildren="1" moAlwaysHideChildren="1" moActivateChildrenAsWell="1"/>
      <GroupHeader>1</GroupHeader>
      <CheatEntries>
        <CheatEntry>
          <ID>4</ID>
          <Description>"HiddenSub"</Description>
          <VariableType>Auto Assembler Script</VariableType>
          <AssemblerScript>[ENABLE]
[DISABLE]
</AssemblerScript>
        </CheatEntry>
      </CheatEntries>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
                .into(),
        )
        .unwrap();

        let mut collapsed = table.initial_folds();
        assert_eq!(collapsed, vec![true, false, true, false]);

        let mut runner = ScriptRunner::default();
        let remap: BTreeMap<usize, usize> =
            table.entries.iter().map(|e| (e.key(), e.key())).collect();

        // Activating HideGroup expands its children (`collapsed[0] = false`).
        let steps_on = plan_activate_steps(&table, &runner.active, 0);
        let outcome_on = execute_transaction(
            table.entries[0].key(),
            true,
            &steps_on,
            BTreeMap::new(),
            |_, _, _| Ok(()),
        );
        runner.apply_outcome(outcome_on, &remap, &table, &mut collapsed);
        assert!(runner.is_active(table.entries[0].key()));
        assert!(!collapsed[0], "moHideChildren must expand on activate");

        // Deactivating HideGroup re-collapses its children (`collapsed[0] = true`).
        let steps_off = plan_deactivate_steps(&table, &runner.active, 0);
        let outcome_off = execute_transaction(
            table.entries[0].key(),
            false,
            &steps_off,
            BTreeMap::new(),
            |_, _, _| Ok(()),
        );
        runner.apply_outcome(outcome_off, &remap, &table, &mut collapsed);
        assert!(!runner.is_active(table.entries[0].key()));
        assert!(collapsed[0], "moHideChildren must collapse on deactivate");

        // AlwaysHiddenGroup stays collapsed whether active or inactive!
        let steps_ah_on = plan_activate_steps(&table, &runner.active, 2);
        let outcome_ah_on = execute_transaction(
            table.entries[2].key(),
            true,
            &steps_ah_on,
            BTreeMap::new(),
            |_, _, _| Ok(()),
        );
        runner.apply_outcome(outcome_ah_on, &remap, &table, &mut collapsed);
        assert!(runner.is_active(table.entries[2].key()));
        assert!(runner.is_active(table.entries[3].key()));
        assert!(
            collapsed[2],
            "moAlwaysHideChildren must keep children collapsed when active"
        );

        let steps_ah_off = plan_deactivate_steps(&table, &runner.active, 2);
        let outcome_ah_off = execute_transaction(
            table.entries[2].key(),
            false,
            &steps_ah_off,
            BTreeMap::new(),
            |_, _, _| Ok(()),
        );
        runner.apply_outcome(outcome_ah_off, &remap, &table, &mut collapsed);
        assert!(
            collapsed[2],
            "moAlwaysHideChildren must keep children collapsed when inactive"
        );
    }

    #[test]
    fn activate_deactivate_children_ordering_and_rollback_on_failure() {
        let table = Table::parse(
            r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>100</ID>
      <Description>"Root"</Description>
      <Options moHideChildren="1" moActivateChildrenAsWell="1" moDeactivateChildrenAsWell="1"/>
      <GroupHeader>1</GroupHeader>
      <CheatEntries>
        <CheatEntry>
          <ID>101</ID>
          <Description>"ChildA"</Description>
          <VariableType>Auto Assembler Script</VariableType>
          <AssemblerScript>[ENABLE]
[DISABLE]
</AssemblerScript>
        </CheatEntry>
        <CheatEntry>
          <ID>102</ID>
          <Description>"NestedGroup"</Description>
          <Options moActivateChildrenAsWell="1" moDeactivateChildrenAsWell="1"/>
          <GroupHeader>1</GroupHeader>
          <CheatEntries>
            <CheatEntry>
              <ID>103</ID>
              <Description>"ChildB1"</Description>
              <VariableType>Auto Assembler Script</VariableType>
              <AssemblerScript>[ENABLE]
[DISABLE]
</AssemblerScript>
            </CheatEntry>
            <CheatEntry>
              <ID>104</ID>
              <Description>"ChildB2"</Description>
              <VariableType>Auto Assembler Script</VariableType>
              <AssemblerScript>[ENABLE]
[DISABLE]
</AssemblerScript>
            </CheatEntry>
          </CheatEntries>
        </CheatEntry>
      </CheatEntries>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
                .into(),
        )
        .unwrap();

        let remap: BTreeMap<usize, usize> =
            table.entries.iter().map(|e| (e.key(), e.key())).collect();
        let mut collapsed = table.initial_folds();
        let mut runner = ScriptRunner::default();

        // 1. Failure on ChildB2 MUST rollback ChildB1 then ChildA in reverse order and leave ZERO active entries!
        let mut log = Vec::<(String, bool)>::new();
        let steps = plan_activate_steps(&table, &runner.active, 0);
        let failed = execute_transaction(
            table.entries[0].key(),
            true,
            &steps,
            BTreeMap::new(),
            |step, enable, _| {
                log.push((step.description.clone(), enable));
                if enable && step.description == "ChildB2" {
                    anyhow::bail!("assert failed on ChildB2");
                }
                Ok(())
            },
        );
        runner.apply_outcome(failed, &remap, &table, &mut collapsed);

        assert_eq!(
            log,
            vec![
                ("ChildA".into(), true),
                ("ChildB1".into(), true),
                ("ChildB2".into(), true),
                ("ChildB1".into(), false),
                ("ChildA".into(), false),
            ],
            "expected forward enable then reverse rollback on failure"
        );
        assert_eq!(runner.active_count(), 0, "no half-activated state allowed");
        assert!(
            collapsed[0],
            "failed activation must keep moHideChildren collapsed"
        );
        assert!(
            runner
                .error(table.entries[4].key())
                .is_some_and(|e| e.contains("assert failed on ChildB2"))
        );
        assert!(
            runner
                .error(table.entries[0].key())
                .is_some_and(|e| e.contains("ChildB2") && e.contains("assert failed on ChildB2"))
        );

        // 2. Successful activation runs children in forward order: ChildA, ChildB1, ChildB2.
        log.clear();
        let steps_ok = plan_activate_steps(&table, &runner.active, 0);
        let ok_on = execute_transaction(
            table.entries[0].key(),
            true,
            &steps_ok,
            BTreeMap::new(),
            |step, enable, _| {
                log.push((step.description.clone(), enable));
                Ok(())
            },
        );
        runner.apply_outcome(ok_on, &remap, &table, &mut collapsed);
        assert_eq!(
            log,
            vec![
                ("ChildA".into(), true),
                ("ChildB1".into(), true),
                ("ChildB2".into(), true),
            ]
        );
        assert_eq!(runner.active_count(), 5);
        assert!(!collapsed[0]);
        assert!(runner.error(table.entries[0].key()).is_none());
        assert!(runner.error(table.entries[4].key()).is_none());

        // 3. Deactivation runs active children in strict reverse order: ChildB2, ChildB1, ChildA.
        log.clear();
        let steps_off = plan_deactivate_steps(&table, &runner.active, 0);
        let ok_off = execute_transaction(
            table.entries[0].key(),
            false,
            &steps_off,
            BTreeMap::new(),
            |step, enable, _| {
                log.push((step.description.clone(), enable));
                Ok(())
            },
        );
        runner.apply_outcome(ok_off, &remap, &table, &mut collapsed);
        assert_eq!(
            log,
            vec![
                ("ChildB2".into(), false),
                ("ChildB1".into(), false),
                ("ChildA".into(), false),
            ]
        );
        assert_eq!(runner.active_count(), 0);
        assert!(collapsed[0]);
    }

    #[test]
    fn remap_and_rekey_preserve_active_and_errors_across_table_mutations() {
        let table = sample_script_table();
        let old_key = table.entries[0].key();
        let mut runner = ScriptRunner::default();
        runner.active.insert(old_key);
        runner.errors.insert(old_key, "sample error".into());

        // Re-parsing in place (like save_copy) preserves entries under new keys.
        let old_keys = vec![old_key];
        let reparsed = Table::parse(table.to_xml().unwrap()).unwrap();
        let new_key = reparsed.entries[0].key();
        runner.rekey(&old_keys, &reparsed);
        assert!(runner.is_active(new_key));
        assert_eq!(runner.error(new_key), Some("sample error"));

        // Remapping against an empty table prunes deleted entries cleanly.
        let empty = Table::empty();
        runner.remap(&empty);
        assert_eq!(runner.active_count(), 0);
        assert!(runner.error(new_key).is_none());
    }

    #[cfg(target_os = "linux")]
    #[inline(never)]
    fn fixture_compute_bonus(value: i32) -> i32 {
        std::hint::black_box(value).wrapping_add(1)
    }

    #[cfg(target_os = "linux")]
    fn maps_contains_addr(pid: u32, addr: u64) -> bool {
        let Ok(text) = std::fs::read_to_string(format!("/proc/{pid}/maps")) else {
            return false;
        };
        text.lines().any(|line| {
            line.split_whitespace()
                .next()
                .and_then(|span| span.split_once('-'))
                .and_then(|(s, e)| {
                    Some((
                        u64::from_str_radix(s, 16).ok()?,
                        u64::from_str_radix(e, 16).ok()?,
                    ))
                })
                .is_some_and(|(s, e)| addr >= s && addr < e)
        })
    }

    #[cfg(target_os = "linux")]
    fn build_cave_script(session: &Session, bonus_fn: u64) -> String {
        let insns = session.disassemble(bonus_fn, 8).unwrap();
        let mut covered = Vec::new();
        let mut hook_len = 0usize;
        for insn in &insns {
            assert!(insn.valid, "invalid prologue instruction: {insn:?}");
            covered.push(insn.clone());
            hook_len += insn.bytes.len();
            if hook_len >= 5 {
                break;
            }
        }
        assert!(
            hook_len >= 5,
            "fixture_compute_bonus too short to hook: {insns:?}"
        );
        let orig_hex: String = covered
            .iter()
            .flat_map(|i| i.bytes.iter())
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ");
        let reasm_lines: String = covered
            .iter()
            .map(|i| format!("  reassemble({:X})\n", i.address))
            .collect();
        let nops = "  nop\n".repeat(hook_len - 5);
        format!(
            r#"[ENABLE]
alloc(newmem, 2048, {bonus_fn:X})
label(returnhere)
assert({bonus_fn:X}, {orig_hex})

newmem:
  mov edi, #100
{reasm_lines}  jmp returnhere

{bonus_fn:X}:
  jmp newmem
{nops}returnhere:

[DISABLE]
{bonus_fn:X}:
  db {orig_hex}
dealloc(newmem)
"#
        )
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn live_code_cave_script_runner_enable_and_disable() {
        use cheat_star::scan::Launched;
        use std::{
            io::{BufRead, BufReader, Write},
            process::{Command, Stdio},
            sync::atomic::{AtomicI32, Ordering::SeqCst},
        };

        if std::env::var_os("CHEAT_STAR_GUI_SCRIPT_FIXTURE").is_some() {
            let lua_target = AtomicI32::new(77);
            let bonus_ptr = fixture_compute_bonus as *const () as usize;
            let data_ptr = lua_target.as_ptr() as usize;
            println!("\nready {bonus_ptr:x} {data_ptr:x}");
            let mut out = std::io::stdout().lock();
            for line in std::io::stdin().lock().lines() {
                let line = line.unwrap();
                let parts: Vec<&str> = line.split_whitespace().collect();
                match parts.as_slice() {
                    ["CALL_BONUS", n] => {
                        let v: i32 = n.parse().unwrap();
                        writeln!(out, "{}", fixture_compute_bonus(v)).unwrap();
                        out.flush().unwrap();
                    }
                    ["READ_DATA"] => {
                        writeln!(out, "{}", lua_target.load(SeqCst)).unwrap();
                        out.flush().unwrap();
                    }
                    ["QUIT"] => {
                        writeln!(out, "OK").unwrap();
                        out.flush().unwrap();
                        break;
                    }
                    _ => {}
                }
            }
            std::hint::black_box(&lua_target);
            return;
        }

        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "desktop::scripts::tests::live_code_cave_script_runner_enable_and_disable",
            "--nocapture",
        ])
        .env("CHEAT_STAR_GUI_SCRIPT_FIXTURE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());

        let mut launched = Launched::spawn(&mut cmd).unwrap();
        let pid = launched.pid();
        let mut lines = BufReader::new(launched.child_mut().stdout.take().unwrap()).lines();
        let (bonus_fn, data_addr) = lines
            .by_ref()
            .map(Result::unwrap)
            .find_map(|s| {
                let rest = s.strip_prefix("ready ")?;
                let mut parts = rest.split_whitespace();
                let b = u64::from_str_radix(parts.next()?, 16).ok()?;
                let d = u64::from_str_radix(parts.next()?, 16).ok()?;
                Some((b, d))
            })
            .unwrap();
        let mut stdin = launched.child_mut().stdin.take().unwrap();
        let mut send = |req: &str| {
            writeln!(stdin, "{req}").unwrap();
            stdin.flush().unwrap();
            lines.next().unwrap().unwrap()
        };

        assert_eq!(send("CALL_BONUS 41"), "42");
        assert_eq!(send("READ_DATA"), "77");

        let session = Arc::new(
            launched
                .attach_writable_with_policy(WritePolicy::CodePatch)
                .unwrap(),
        );
        let cave_script = build_cave_script(&session, bonus_fn);
        let xml = format!(
            r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Bonus Cave Hook"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{cave_script}]]></AssemblerScript>
    </CheatEntry>
    <CheatEntry>
      <ID>2</ID>
      <Description>"Lua Write Script"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
writeInteger(0x{data_addr:X}, 555)
[DISABLE]
writeInteger(0x{data_addr:X}, 77)
]]></AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
        );

        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        app.scanner.session = Some(Arc::clone(&session));
        app.doc = Some(Editor::new(Table::parse(xml.clone()).unwrap(), None));

        // Initial render at 760x480: allow_scripts is false, "[ ]" toggle exists, Allow scripts visible.
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Allow scripts").is_some());
        assert!(!app.doc.as_ref().unwrap().scripts.allow_scripts());
        assert_eq!(app.doc.as_ref().unwrap().scripts.active_count(), 0);
        assert_eq!(send("CALL_BONUS 41"), "42");

        // Opt-in via the GUI checkbox!
        click(&ctx, &mut app, "Allow scripts");
        let out = frame(&ctx, &mut app, vec![]);
        assert!(app.doc.as_ref().unwrap().scripts.allow_scripts());
        assert!(label(&out, "Scripts enabled").is_some());

        // 1. Activate the AA code-cave script entry via ScriptRunner!
        {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, 0).unwrap();
        }
        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            if !app.doc.as_ref().unwrap().scripts.busy() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let doc = app.doc.as_ref().unwrap();
        let cave_key = doc.table.entries[0].key();
        assert!(
            doc.scripts.is_active(cave_key),
            "cave script failed: {:?}",
            doc.scripts.error(cave_key)
        );
        let cave_alloc = session
            .named_allocation("newmem")
            .expect("newmem allocation must exist while active");
        assert!(
            maps_contains_addr(pid, cave_alloc.address),
            "cave must be mapped in /proc/{pid}/maps"
        );
        assert_eq!(send("CALL_BONUS 41"), "101");
        // XML table bytes must remain completely untouched!
        assert!(!doc.table.changed());
        assert_eq!(doc.table.to_xml().unwrap(), xml);

        // 2. Deactivate the AA code-cave script entry via ScriptRunner!
        {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, 0).unwrap();
        }
        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            if !app.doc.as_ref().unwrap().scripts.busy() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let doc = app.doc.as_ref().unwrap();
        assert!(
            !doc.scripts.is_active(cave_key),
            "cave disable failed: {:?}",
            doc.scripts.error(cave_key)
        );
        assert!(session.named_allocation("newmem").is_none());
        assert!(
            !maps_contains_addr(pid, cave_alloc.address),
            "cave must be unmapped after deactivate"
        );
        assert_eq!(send("CALL_BONUS 41"), "42");

        // 3. Activate and deactivate the Lua script entry via ScriptRunner!
        {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, 1).unwrap();
        }
        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            if !app.doc.as_ref().unwrap().scripts.busy() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let doc = app.doc.as_ref().unwrap();
        let lua_key = doc.table.entries[1].key();
        assert!(
            doc.scripts.is_active(lua_key),
            "lua script enable failed: {:?}",
            doc.scripts.error(lua_key)
        );
        assert_eq!(send("READ_DATA"), "555");

        {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, 1).unwrap();
        }
        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            if !app.doc.as_ref().unwrap().scripts.busy() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let doc = app.doc.as_ref().unwrap();
        assert!(
            !doc.scripts.is_active(lua_key),
            "lua script disable failed: {:?}",
            doc.scripts.error(lua_key)
        );
        assert_eq!(send("READ_DATA"), "77");
        assert!(!doc.table.changed());
        assert_eq!(doc.table.to_xml().unwrap(), xml);

        assert_eq!(send("QUIT"), "OK");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn headless_gui_row_toggle_error_banner_and_italian_layout_at_760x480() {
        use crate::desktop::i18n::Language;
        use cheat_star::scan::Launched;
        use std::process::{Command, Stdio};

        let mut cmd = Command::new("sleep");
        cmd.arg("30").stdin(Stdio::null()).stdout(Stdio::null());
        let launched = Launched::spawn(&mut cmd).unwrap();

        let xml = r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Master Group"</Description>
      <Options moHideChildren="1" moActivateChildrenAsWell="1" moDeactivateChildrenAsWell="1"/>
      <GroupHeader>1</GroupHeader>
      <CheatEntries>
        <CheatEntry>
          <ID>2</ID>
          <Description>"Failing AA"</Description>
          <VariableType>Auto Assembler Script</VariableType>
          <AssemblerScript>[ENABLE]
assert(1000, DE AD BE EF)
[DISABLE]
</AssemblerScript>
        </CheatEntry>
      </CheatEntries>
    </CheatEntry>
    <CheatEntry>
      <ID>3</ID>
      <Description>"Toggle Group"</Description>
      <Options moHideChildren="1"/>
      <GroupHeader>1</GroupHeader>
      <CheatEntries>
        <CheatEntry>
          <ID>4</ID>
          <Description>"Nested Leaf"</Description>
          <VariableType>4 Bytes</VariableType>
          <Address>2000</Address>
        </CheatEntry>
      </CheatEntries>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#;

        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        app.scanner.hidden = true;
        let ro = Arc::new(launched.attach().unwrap());
        app.scanner.session = Some(ro);
        app.doc = Some(Editor::new(Table::parse(xml.into()).unwrap(), None));

        // 1. ReadOnly session: "Allow scripts" is visible & disabled; clicking it must NOT enable scripts.
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Allow scripts").is_some());
        assert!(label(&out, "Read-only session").is_some());
        click(&ctx, &mut app, "Allow scripts");
        assert!(!app.doc.as_ref().unwrap().scripts.allow_scripts());

        // 2. Switch to ReadWrite session: opt-in stays false until user clicks "Allow scripts".
        let rw = Arc::new(
            launched
                .attach_writable_with_policy(WritePolicy::CodePatch)
                .unwrap(),
        );
        app.scanner.session = Some(rw);
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Allow scripts").is_some());
        assert!(!app.doc.as_ref().unwrap().scripts.allow_scripts());
        click(&ctx, &mut app, "Allow scripts");
        let out = frame(&ctx, &mut app, vec![]);
        assert!(app.doc.as_ref().unwrap().scripts.allow_scripts());
        assert!(label(&out, "Scripts enabled").is_some());

        // 3. Click "Activate" in Inspector on Master Group (index 0): child assert fails -> error banner shown, zero active.
        click(&ctx, &mut app, "Activate");
        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            if !app.doc.as_ref().unwrap().scripts.busy() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let out = frame(&ctx, &mut app, vec![]);
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.scripts.active_count(), 0);
        assert!(doc.collapsed[0], "failed group must stay collapsed");
        assert!(doc.scripts.error(doc.table.entries[0].key()).is_some());
        assert!(label(&out, "Error").is_some());
        assert!(label(&out, "Copy error").is_some());
        assert!(label(&out, "Dismiss").is_some());
        click(&ctx, &mut app, "Dismiss");
        assert!(
            app.doc
                .as_ref()
                .unwrap()
                .scripts
                .error(app.doc.as_ref().unwrap().table.entries[0].key())
                .is_none()
        );

        // 4. Select Toggle Group (moHideChildren) and activate via Inspector, then deactivate via row "[x]"!
        click(&ctx, &mut app, "Toggle Group");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Activate");
        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            if !app.doc.as_ref().unwrap().scripts.busy() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let out = frame(&ctx, &mut app, vec![]);
        let doc = app.doc.as_ref().unwrap();
        assert!(doc.scripts.is_active(doc.table.entries[2].key()));
        assert!(!doc.collapsed[2], "moHideChildren must expand Toggle Group");
        assert!(label(&out, "[x]").is_some());
        assert!(label(&out, "1 script active").is_some());
        assert!(label(&out, "Nested Leaf").is_some());

        // Click "[x]" in the table row to deactivate and re-collapse!
        click(&ctx, &mut app, "[x]");
        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            if !app.doc.as_ref().unwrap().scripts.busy() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let out = frame(&ctx, &mut app, vec![]);
        let doc = app.doc.as_ref().unwrap();
        assert!(!doc.scripts.is_active(doc.table.entries[2].key()));
        assert!(
            doc.collapsed[2],
            "moHideChildren must collapse Toggle Group"
        );
        assert!(label(&out, "Nested Leaf").is_none());

        // 5. Italian localization check at 760x480 minimum layout (zero clipped labels!).
        app.settings.test_language(Language::Italian);
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Consenti script").is_some());
        assert!(label(&out, "Script abilitati").is_some());
        assert!(label(&out, "Attiva").is_some());

        // 6. Disconnecting resets allow_scripts cleanly!
        app.scanner.session = None;
        frame(&ctx, &mut app, vec![]);
        assert!(!app.doc.as_ref().unwrap().scripts.allow_scripts());
        assert_eq!(app.doc.as_ref().unwrap().scripts.active_count(), 0);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn script_runner_persists_lua_globals_and_timers_across_toggles() {
        use cheat_star::scan::Launched;
        use std::{
            io::{BufRead, BufReader, Write},
            process::{Command, Stdio},
            sync::atomic::{AtomicI32, Ordering::SeqCst},
        };

        if std::env::var_os("CHEAT_STAR_GUI_PERSIST_FIXTURE").is_some() {
            let counter = AtomicI32::new(10);
            let addr = counter.as_ptr() as usize;
            println!("\nready {addr:x}");
            let mut out = std::io::stdout().lock();
            for line in std::io::stdin().lock().lines() {
                let line = line.unwrap();
                match line.trim() {
                    "READ" => {
                        writeln!(out, "{}", counter.load(SeqCst)).unwrap();
                        out.flush().unwrap();
                    }
                    "QUIT" => {
                        writeln!(out, "OK").unwrap();
                        out.flush().unwrap();
                        break;
                    }
                    _ => {}
                }
            }
            std::hint::black_box(&counter);
            return;
        }

        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "desktop::scripts::tests::script_runner_persists_lua_globals_and_timers_across_toggles",
            "--nocapture",
        ])
        .env("CHEAT_STAR_GUI_PERSIST_FIXTURE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());

        let mut launched = Launched::spawn(&mut cmd).unwrap();
        let mut lines = BufReader::new(launched.child_mut().stdout.take().unwrap()).lines();
        let data_addr = lines
            .by_ref()
            .map(Result::unwrap)
            .find_map(|s| u64::from_str_radix(s.strip_prefix("ready ")?, 16).ok())
            .unwrap();
        let mut stdin = launched.child_mut().stdin.take().unwrap();
        let mut send = |req: &str| {
            writeln!(stdin, "{req}").unwrap();
            stdin.flush().unwrap();
            lines.next().unwrap().unwrap()
        };
        assert_eq!(send("READ"), "10");

        let session = Arc::new(
            launched
                .attach_writable_with_policy(WritePolicy::CodePatch)
                .unwrap(),
        );
        let xml = format!(
            r#"<CheatTable CheatEngineTableVersion="45">
  <LuaScript><![CDATA[
INIT_COUNT = (INIT_COUNT or 0) + 1
]]></LuaScript>
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Script A"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
assert(INIT_COUNT == 1)
S = {{ n = 1 }}
function bump(x) S.n = S.n + x; return S.n end
t = createTimer()
t.Interval = 25
t.OnTimer = function()
  writeInteger(0x{data_addr:X}, readInteger(0x{data_addr:X}) + 1)
end
print('A enabled')
[DISABLE]
assert(type(S) == 'table' and S.n == 42)
if t then t.destroy(); t = nil end
print('A disabled')
]]></AssemblerScript>
    </CheatEntry>
    <CheatEntry>
      <ID>2</ID>
      <Description>"Script B"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
assert(type(S) == 'table')
local v = bump(41)
assert(v == 42)
print('B=' .. tostring(v))
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
        );

        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        app.scanner.hidden = true;
        app.scanner.session = Some(session);
        app.doc = Some(Editor::new(Table::parse(xml).unwrap(), None));

        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Allow scripts");
        frame(&ctx, &mut app, vec![]);

        // Enable Script A.
        {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, 0).unwrap();
        }
        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            if !app.doc.as_ref().unwrap().scripts.busy() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        {
            let doc = app.doc.as_ref().unwrap();
            let key_a = doc.table.entries[0].key();
            assert!(
                doc.scripts.is_active(key_a),
                "Script A failed: {:?}",
                doc.scripts.error(key_a)
            );
            assert_eq!(doc.scripts.active_timers(), 1);
        }

        // Pump GUI frames for ~180ms so ScriptRunner's real-time timer pulse fires >= 2 ticks!
        let timer_start = Instant::now();
        while timer_start.elapsed() < Duration::from_millis(180) {
            frame(&ctx, &mut app, vec![]);
            thread::sleep(Duration::from_millis(15));
        }
        let ticked: i32 = send("READ").parse().unwrap();
        assert!(
            ticked >= 12,
            "expected live timer to increment >= 2 times, got {ticked}"
        );

        // Enable Script B on the SAME persistent VM!
        {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, 1).unwrap();
        }
        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            if !app.doc.as_ref().unwrap().scripts.busy() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        {
            let doc = app.doc.as_ref().unwrap();
            let key_b = doc.table.entries[1].key();
            assert!(
                doc.scripts.is_active(key_b),
                "Script B failed: {:?}",
                doc.scripts.error(key_b)
            );
        }

        // Disable Script A: sees S.n == 42 and destroys the timer!
        {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, 0).unwrap();
        }
        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            if !app.doc.as_ref().unwrap().scripts.busy() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let out = frame(&ctx, &mut app, vec![]);
        let doc = app.doc.as_ref().unwrap();
        let key_a = doc.table.entries[0].key();
        assert!(
            !doc.scripts.is_active(key_a),
            "Script A disable failed: {:?}",
            doc.scripts.error(key_a)
        );
        assert_eq!(doc.scripts.active_timers(), 0);
        assert_eq!(
            doc.scripts.lua_log().iter().cloned().collect::<Vec<_>>(),
            vec!["A enabled", "B=42", "A disabled"]
        );
        assert!(label(&out, "Lua output").is_some());

        assert_eq!(send("QUIT"), "OK");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn headless_gui_lua_modals_render_at_760x480_and_cancel_on_disconnect() {
        use cheat_star::scan::Launched;
        use std::process::{Command, Stdio};

        let mut cmd = Command::new("sleep");
        cmd.arg("30").stdin(Stdio::null()).stdout(Stdio::null());
        let launched = Launched::spawn(&mut cmd).unwrap();
        let session = Arc::new(
            launched
                .attach_writable_with_policy(WritePolicy::CodePatch)
                .unwrap(),
        );

        let xml = r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Interactive Flow"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{$lua}
[ENABLE]
local val = inputQuery('Set Value', 'Enter new value:', '123')
local sl = createStringList()
sl.add('Alpha')
sl.add('Beta')
local idx, name = showSelectionList('Choose Mode', 'Pick one:', sl)
writeToClipboard(tostring(val) .. ':' .. tostring(name))
print(tostring(val), tostring(idx), tostring(name), readFromClipboard())
print(readFromClipboard())
assert(readFromClipboard() == '')
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
    <CheatEntry>
      <ID>2</ID>
      <Description>"Disconnect Modal"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{$lua}
[ENABLE]
inputQuery('Pending Dialog', 'Waiting for disconnect', '')
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#;

        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        app.scanner.hidden = true;
        app.scanner.session = Some(session);
        app.doc = Some(Editor::new(Table::parse(xml.into()).unwrap(), None));

        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Allow scripts");
        frame(&ctx, &mut app, vec![]);

        // 1. Trigger Interactive Flow -> InputQuery modal opens at 760x480!
        {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, 0).unwrap();
        }
        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            if app.doc.as_ref().unwrap().scripts.modal_open() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let out = frame(&ctx, &mut app, vec![]);
        assert!(app.doc.as_ref().unwrap().scripts.modal_open());
        assert!(label(&out, "Set Value").is_some());
        assert!(label(&out, "Enter new value:").is_some());
        assert!(label(&out, "OK").is_some());
        assert!(label(&out, "Cancel").is_some());
        click(&ctx, &mut app, "OK");

        // 2. SelectionList modal opens next at 760x480!
        for _ in 0..400 {
            let out = frame(&ctx, &mut app, vec![]);
            if label(&out, "Choose Mode").is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Choose Mode").is_some());
        assert!(label(&out, "Pick one:").is_some());
        assert!(label(&out, "Alpha").is_some());
        assert!(label(&out, "Beta").is_some());
        click(&ctx, &mut app, "Beta");
        click(&ctx, &mut app, "OK");

        // A new read starts empty, including after a different external paste.
        for (text, button) in [
            ("external", "Share"),
            ("updated", "Share"),
            ("private", "Cancel"),
        ] {
            for _ in 0..400 {
                let out = frame(&ctx, &mut app, vec![]);
                if label(&out, "Share text with Lua").is_some() {
                    break;
                }
                thread::sleep(Duration::from_millis(5));
            }
            frame(&ctx, &mut app, vec![]);
            assert!(matches!(&app.doc.as_ref().unwrap().scripts.active_modal,
                Some(ActiveUiModal::Clipboard {buffer,..}) if buffer.is_empty()));
            frame(&ctx, &mut app, vec![egui::Event::Paste(text.into())]);
            click(&ctx, &mut app, button);
        }

        // Wait for script completion.
        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            if !app.doc.as_ref().unwrap().scripts.busy() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let doc = app.doc.as_ref().unwrap();
        let key0 = doc.table.entries[0].key();
        assert!(
            doc.scripts.is_active(key0),
            "interactive script failed: {:?}",
            doc.scripts.error(key0)
        );
        assert_eq!(
            doc.scripts.lua_log().iter().cloned().collect::<Vec<_>>(),
            vec!["123\t1\tBeta\texternal", "updated"]
        );

        // 3. Trigger Disconnect Modal -> disconnect while modal is open -> closes & cancels cleanly!
        {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, 1).unwrap();
        }
        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            if app.doc.as_ref().unwrap().scripts.modal_open() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(app.doc.as_ref().unwrap().scripts.modal_open());

        let t0 = Instant::now();
        app.scanner.session = None;
        frame(&ctx, &mut app, vec![]);
        assert!(
            t0.elapsed() < Duration::from_secs(1),
            "disconnect hung while Lua modal was open"
        );
        let doc = app.doc.as_ref().unwrap();
        assert!(!doc.scripts.modal_open());
        assert!(!doc.scripts.busy());
        assert!(!doc.scripts.allow_scripts());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn script_runner_table_reorder_and_append_never_runs_wrong_entry() {
        use cheat_star::scan::Launched;
        use std::process::{Command, Stdio};

        let mut cmd = Command::new("sleep");
        cmd.arg("30").stdin(Stdio::null()).stdout(Stdio::null());
        let launched = Launched::spawn(&mut cmd).unwrap();
        let session = Arc::new(
            launched
                .attach_writable_with_policy(WritePolicy::CodePatch)
                .unwrap(),
        );

        let xml = r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Entry A"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{$lua}
[ENABLE]
S = { tag = 'A' }
print('ran A enable')
[DISABLE]
assert(S.tag == 'A')
print('ran A disable')
]]></AssemblerScript>
    </CheatEntry>
    <CheatEntry>
      <ID>2</ID>
      <Description>"Entry B"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{$lua}
[ENABLE]
assert(S.tag == 'A')
print('ran B enable')
[DISABLE]
print('ran B disable')
]]></AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#;

        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        app.scanner.hidden = true;
        app.scanner.session = Some(session);
        app.doc = Some(Editor::new(Table::parse(xml.into()).unwrap(), None));

        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Allow scripts");
        frame(&ctx, &mut app, vec![]);

        let wait_idle = |ctx: &Context, app: &mut App| {
            for _ in 0..400 {
                frame(ctx, app, vec![]);
                if !app.doc.as_ref().unwrap().scripts.busy() {
                    break;
                }
                thread::sleep(Duration::from_millis(5));
            }
        };

        // 1. Enable Entry A (currently at index 0).
        {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, 0).unwrap();
        }
        wait_idle(&ctx, &mut app);
        let key_a = app.doc.as_ref().unwrap().table.entries[0].key();
        let key_b = app.doc.as_ref().unwrap().table.entries[1].key();
        assert!(app.doc.as_ref().unwrap().scripts.is_active(key_a));

        // 2. Reorder table: move Entry B above Entry A (now index 0 = B, index 1 = A)!
        {
            let doc = app.doc.as_mut().unwrap();
            doc.table.entries.swap(0, 1);
            doc.table.entries[0].end = 1;
            doc.table.entries[1].end = 2;
            doc.scripts.remap(&doc.table);
            assert_eq!(doc.table.entries[0].key(), key_b);
            assert_eq!(doc.table.entries[1].key(), key_a);
            doc.scripts.toggle(&ctx, &doc.table, 0).unwrap();
        }
        wait_idle(&ctx, &mut app);
        assert!(app.doc.as_ref().unwrap().scripts.is_active(key_b));

        // 3. Disable Entry A at its new index 1 -> must run Entry A's disable, NOT Entry B!
        {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, 1).unwrap();
        }
        wait_idle(&ctx, &mut app);
        assert!(!app.doc.as_ref().unwrap().scripts.is_active(key_a));
        assert_eq!(
            app.doc
                .as_ref()
                .unwrap()
                .scripts
                .lua_log()
                .iter()
                .cloned()
                .collect::<Vec<_>>(),
            vec!["ran A enable", "ran B enable", "ran A disable"]
        );

        // 4. Duplicate an entry while B is active -> toggling the newly added entry must
        //    report a clear error instead of executing the wrong script.
        let new_idx = {
            let doc = app.doc.as_mut().unwrap();
            let dup = doc.table.duplicate(&[0]).unwrap()[0];
            doc.collapsed.resize(doc.table.entries.len(), false);
            doc.scripts.remap(&doc.table);
            dup
        };
        {
            let doc = app.doc.as_mut().unwrap();
            assert!(doc.scripts.toggle(&ctx, &doc.table, new_idx).is_err());
            assert!(
                doc.scripts
                    .error(doc.table.entries[new_idx].key())
                    .is_some()
            );
        }

        // 5. Deactivate Entry B (so active is empty) -> toggling new entry reloads VM cleanly!
        {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, 0).unwrap();
        }
        wait_idle(&ctx, &mut app);
        assert_eq!(app.doc.as_ref().unwrap().scripts.active_count(), 0);
        {
            let doc = app.doc.as_mut().unwrap();
            // Running duplicated Entry B without S fails with Lua error (assert(S.tag == 'A')),
            // proving the VM cleanly reloaded with the new table and ran the new entry!
            doc.scripts.toggle(&ctx, &doc.table, new_idx).unwrap();
        }
        wait_idle(&ctx, &mut app);
        let new_key = app.doc.as_ref().unwrap().table.entries[new_idx].key();
        assert!(
            app.doc
                .as_ref()
                .unwrap()
                .scripts
                .error(new_key)
                .is_some_and(|e| !e.contains("Table structure changed"))
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn script_runner_disconnect_cancels_first_toggle_sleep_promptly() {
        use cheat_star::scan::Launched;
        use std::process::{Command, Stdio};

        let mut cmd = Command::new("sleep");
        cmd.arg("30").stdin(Stdio::null()).stdout(Stdio::null());
        let launched = Launched::spawn(&mut cmd).unwrap();
        let session = Arc::new(
            launched
                .attach_writable_with_policy(WritePolicy::CodePatch)
                .unwrap(),
        );

        let xml = r#"<CheatTable CheatEngineTableVersion="45">
  <LuaScript><![CDATA[sleep(3000)]]></LuaScript>
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Slow Init Script"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{$lua}
[ENABLE]
print('should never run')
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#;

        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        app.scanner.hidden = true;
        app.scanner.session = Some(session);
        app.doc = Some(Editor::new(Table::parse(xml.into()).unwrap(), None));

        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Allow scripts");
        frame(&ctx, &mut app, vec![]);

        // First toggle spawns PersistentLiveLua::start() which enters sleep(3000).
        {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, 0).unwrap();
            assert!(doc.scripts.busy());
        }
        thread::sleep(Duration::from_millis(35));

        // Disconnect while start() is still running sleep(3000) -> cancels promptly without hanging!
        let t0 = Instant::now();
        app.scanner.session = None;
        frame(&ctx, &mut app, vec![]);
        assert!(
            t0.elapsed() < Duration::from_millis(300),
            "disconnect blocked during first-toggle sleep: {:?}",
            t0.elapsed()
        );
        let doc = app.doc.as_ref().unwrap();
        assert!(!doc.scripts.busy());
        assert!(!doc.scripts.allow_scripts());
        assert!(doc.scripts.lua_log().is_empty());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn headless_gui_message_dialog_and_long_prompts_keep_buttons_clickable_at_760x480() {
        use cheat_star::scan::Launched;
        use std::process::{Command, Stdio};

        let mut cmd = Command::new("sleep");
        cmd.arg("30").stdin(Stdio::null()).stdout(Stdio::null());
        let launched = Launched::spawn(&mut cmd).unwrap();
        let session = Arc::new(
            launched
                .attach_writable_with_policy(WritePolicy::CodePatch)
                .unwrap(),
        );

        let xml = r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Long Modals"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{$lua}
[ENABLE]
local longTitle = string.rep('VeryLongModalTitle_', 8)
local longPrompt = string.rep('Line of detailed prompt text explaining the option.\n', 25)
local v = inputQuery(longTitle, longPrompt, 'okval')
assert(v == 'okval')
local sl = createStringList()
for i = 1, 25 do sl.add('Option ' .. tostring(i)) end
local longCaption = string.rep('Caption line for selection list.\n', 18)
local idx, name = showSelectionList(longTitle, longCaption, sl)
assert(idx == 0 and name == 'Option 1')
local ans = messageDialog('Confirm Long', string.rep('Detailed confirmation line.\n', 20), mtConfirmation, mbYes, mbNo)
assert(ans == mrYes)
print('all-modals-ok')
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#;

        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        app.scanner.hidden = true;
        app.scanner.session = Some(session);
        app.doc = Some(Editor::new(Table::parse(xml.into()).unwrap(), None));

        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Allow scripts");
        frame(&ctx, &mut app, vec![]);

        {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, 0).unwrap();
        }

        // 1. Long InputQuery: OK & Cancel must remain unclipped and clickable at 760x480!
        for _ in 0..400 {
            let out = frame(&ctx, &mut app, vec![]);
            if app.doc.as_ref().unwrap().scripts.modal_open() && label(&out, "OK").is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "OK").is_some());
        assert!(label(&out, "Cancel").is_some());
        click(&ctx, &mut app, "OK");

        // 2. Long SelectionList: Option 1, OK & Cancel must remain unclipped and clickable!
        for _ in 0..400 {
            let out = frame(&ctx, &mut app, vec![]);
            if label(&out, "Option 1").is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Option 1").is_some());
        assert!(label(&out, "OK").is_some());
        assert!(label(&out, "Cancel").is_some());
        click(&ctx, &mut app, "OK");

        // 3. Long MessageDialog: Yes & No must remain unclipped and clickable!
        for _ in 0..400 {
            let out = frame(&ctx, &mut app, vec![]);
            if label(&out, "Yes").is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Confirm Long").is_some());
        assert!(label(&out, "Yes").is_some());
        assert!(label(&out, "No").is_some());
        click(&ctx, &mut app, "Yes");

        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            if !app.doc.as_ref().unwrap().scripts.busy() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let doc = app.doc.as_ref().unwrap();
        let key0 = doc.table.entries[0].key();
        assert!(
            doc.scripts.is_active(key0),
            "long modals failed: {:?}",
            doc.scripts.error(key0)
        );
        assert_eq!(
            doc.scripts.lua_log().iter().cloned().collect::<Vec<_>>(),
            vec!["all-modals-ok"]
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn row_checkbox_hit_test_and_quick_consent_activates_live_script_at_760x480() {
        use crate::desktop::i18n::Language;
        use crate::desktop::tests::click_with;
        use cheat_star::scan::Launched;
        use std::{
            io::{BufRead, BufReader, Write},
            process::{Command, Stdio},
            sync::atomic::{AtomicI32, Ordering::SeqCst},
        };

        if std::env::var_os("CHEAT_STAR_GUI_ROW_CHECKBOX_FIXTURE").is_some() {
            let value = AtomicI32::new(77);
            println!("\nready {:x}", value.as_ptr() as usize);
            let mut out = std::io::stdout().lock();
            for line in std::io::stdin().lock().lines() {
                let line = line.unwrap();
                match line.trim() {
                    "READ" => {
                        writeln!(out, "{}", value.load(SeqCst)).unwrap();
                        out.flush().unwrap();
                    }
                    "QUIT" => {
                        writeln!(out, "OK").unwrap();
                        out.flush().unwrap();
                        break;
                    }
                    _ => {}
                }
            }
            std::hint::black_box(&value);
            return;
        }

        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "desktop::scripts::tests::row_checkbox_hit_test_and_quick_consent_activates_live_script_at_760x480",
            "--nocapture",
        ])
        .env("CHEAT_STAR_GUI_ROW_CHECKBOX_FIXTURE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());

        let mut launched = Launched::spawn(&mut cmd).unwrap();
        let mut lines = BufReader::new(launched.child_mut().stdout.take().unwrap()).lines();
        let data_addr = lines
            .by_ref()
            .map(Result::unwrap)
            .find_map(|s| u64::from_str_radix(s.strip_prefix("ready ")?, 16).ok())
            .unwrap();
        let mut stdin = launched.child_mut().stdin.take().unwrap();
        let mut send = |req: &str| {
            writeln!(stdin, "{req}").unwrap();
            stdin.flush().unwrap();
            lines.next().unwrap().unwrap()
        };
        assert_eq!(send("READ"), "77");

        let xml = format!(
            r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Boost Script"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
writeInteger(0x{data_addr:X}, 4242)
[DISABLE]
writeInteger(0x{data_addr:X}, 77)
]]></AssemblerScript>
    </CheatEntry>
    <CheatEntry>
      <ID>2</ID>
      <Description>"Live Counter"</Description>
      <VariableType>4 Bytes</VariableType>
      <Address>{data_addr:X}</Address>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
        );

        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        app.scanner.hidden = true;
        app.doc = Some(Editor::new(Table::parse(xml).unwrap(), None));

        // 1. Disconnected: clicking "[ ]" on the script row opens Scanner + focuses Process picker, never activates.
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "[ ]").is_some());
        click(&ctx, &mut app, "[ ]");
        let out = frame(&ctx, &mut app, vec![]);
        assert!(!app.scanner.hidden);
        assert!(label(&out, "Connect a process in Scanner first").is_some());
        assert!(!app.doc.as_ref().unwrap().rename);
        assert_eq!(send("READ"), "77");

        // 2. Attach ReadOnly (Scanner hidden): clicking actual "[ ]" coordinates opens QuickConsent (never swallowed by row!).
        let ro = Arc::new(launched.attach().unwrap());
        app.scanner.session = Some(ro);
        app.scanner.hidden = true;
        frame(&ctx, &mut app, vec![]);

        click(&ctx, &mut app, "[ ]");
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Enable writes and scripts?").is_some());
        assert!(label(&out, "Enable & activate").is_some());
        assert!(label(&out, "Cancel").is_some());
        assert!(!app.doc.as_ref().unwrap().rename);
        assert!(!app.scanner.session.as_ref().unwrap().is_writable());
        assert!(!app.doc.as_ref().unwrap().scripts.allow_scripts());
        assert_eq!(send("READ"), "77");

        // Verify Italian consent modal + session bar at 760x480 have zero clipped labels.
        app.settings.test_language(Language::Italian);
        let out_it = frame(&ctx, &mut app, vec![]);
        assert!(label(&out_it, "Abilitare scritture e script?").is_some());
        assert!(label(&out_it, "Abilita e attiva").is_some());
        assert!(label(&out_it, "Browser memoria").is_some());
        app.settings.test_language(Language::English);
        frame(&ctx, &mut app, vec![]);

        // Cancel leaves ReadOnly and script inactive.
        click(&ctx, &mut app, "Cancel");
        frame(&ctx, &mut app, vec![]);
        assert!(!app.scanner.session.as_ref().unwrap().is_writable());
        assert!(!app.doc.as_ref().unwrap().scripts.allow_scripts());
        assert_eq!(send("READ"), "77");

        // 3. Right-click script row in the table (x < 400, not the Inspector description field) -> "Activate script" -> QuickConsent -> "Enable & activate" runs script live!
        let row_pos = {
            let out = frame(&ctx, &mut app, vec![]);
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "Boost Script" && t.pos.x < 400. => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("table row for Boost Script")
        };
        for pressed in [true, false] {
            frame(
                &ctx,
                &mut app,
                vec![
                    egui::Event::PointerMoved(row_pos),
                    egui::Event::PointerButton {
                        pos: row_pos,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Activate script").is_some());
        click(&ctx, &mut app, "Activate script");
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Enable & activate").is_some());
        click(&ctx, &mut app, "Enable & activate");

        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            let doc = app.doc.as_ref().unwrap();
            let key0 = doc.table.entries[0].key();
            if doc.scripts.is_active(key0) && !doc.scripts.busy() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let out = frame(&ctx, &mut app, vec![]);
        let doc = app.doc.as_ref().unwrap();
        let key0 = doc.table.entries[0].key();
        assert!(app.scanner.session.as_ref().unwrap().is_writable());
        assert!(doc.scripts.allow_scripts());
        assert!(
            doc.scripts.is_active(key0),
            "script activation failed: {:?}",
            doc.scripts.error(key0)
        );
        assert!(label(&out, "[x]").is_some());
        assert_eq!(send("READ"), "4242");

        // 4. Click "[x]" directly on the row to deactivate and restore 77!
        click(&ctx, &mut app, "[x]");
        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            let doc = app.doc.as_ref().unwrap();
            if !doc.scripts.is_active(key0) && !doc.scripts.busy() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!app.doc.as_ref().unwrap().scripts.is_active(key0));
        assert_eq!(send("READ"), "77");

        // 5. Switch back to ReadOnly, right-click value row -> "Change value" & "Freeze value" present, confirm freezes live!
        click(&ctx, &mut app, "Switch to read-only");
        for _ in 0..200 {
            frame(&ctx, &mut app, vec![]);
            if app
                .scanner
                .session
                .as_ref()
                .is_some_and(|s| !s.is_writable())
            {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!app.scanner.session.as_ref().unwrap().is_writable());
        click_with(
            &ctx,
            &mut app,
            "Live Counter",
            egui::PointerButton::Secondary,
        );
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Change value").is_some());
        assert!(label(&out, "Freeze value").is_some());
        click(&ctx, &mut app, "Freeze value");
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Enable writes & freeze").is_some());
        click(&ctx, &mut app, "Enable writes & freeze");
        for _ in 0..400 {
            frame(&ctx, &mut app, vec![]);
            let doc = app.doc.as_ref().unwrap();
            let key1 = doc.table.entries[1].key();
            if app
                .scanner
                .session
                .as_ref()
                .is_some_and(|s| s.is_writable())
                && doc.watches.is_frozen(key1)
            {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let doc = app.doc.as_ref().unwrap();
        let key1 = doc.table.entries[1].key();
        assert!(doc.watches.is_frozen(key1));
        assert_eq!(doc.watches.frozen_value(key1).as_deref(), Some("77"));

        assert_eq!(send("QUIT"), "OK");
    }
}
