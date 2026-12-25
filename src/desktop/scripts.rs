//! Opt-in, non-blocking `.CT` script execution and group activation options.
//!
//! Opening a table never activates or executes any script automatically.
//! Execution requires both an attached `AccessMode::ReadWrite` session and an
//! explicit per-session user opt-in (`allow_scripts`), which resets automatically
//! on disconnect, process switch, read-only downgrade, or table reload.
use crate::desktop::i18n::tr;
use crate::desktop::{ACCENT, AMBER, MUTED, TEXT};
use anyhow::{Context as _, Result, ensure};
use cheat_star::{
    Entry, EntryOptions, Table,
    compat::{Script, run_aa_script_session},
    lua::{RecordSelector, Session as LuaSession},
    scan::{Process, Session, WritePolicy},
};
use eframe::egui::{self, Button, Color32, Context, RichText, Ui};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Weak, mpsc},
    thread,
    time::Duration,
};

const LUA_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(25);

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
    index: usize,
    key: usize,
    id: String,
    description: String,
    script: Option<String>,
}

impl Step {
    fn from_entry(index: usize, entry: &Entry) -> Self {
        Self {
            index,
            key: entry.key(),
            id: entry.id.clone(),
            description: if entry.description.value.is_empty() {
                format!("#{}", entry.id)
            } else {
                entry.description.value.clone()
            },
            script: entry.script.clone(),
        }
    }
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
}

struct PendingScriptJob {
    root_key: usize,
    in_flight: BTreeSet<usize>,
    /// Translates keys captured when the job started if the table is re-keyed mid-flight.
    key_remap: BTreeMap<usize, usize>,
    rx: mpsc::Receiver<ScriptJobOutcome>,
}

#[derive(Default)]
pub(super) struct ScriptRunner {
    session: Weak<Session>,
    process: Option<Process>,
    writable: bool,
    allow_scripts: bool,
    active: BTreeSet<usize>,
    errors: BTreeMap<usize, String>,
    symbols: BTreeMap<String, u64>,
    pending: Option<PendingScriptJob>,
}

impl ScriptRunner {
    /// Synchronize with the scanner's live session.
    /// Any session change (disconnect, process switch, read-only downgrade, or
    /// re-attach) resets `allow_scripts` to `false` and clears active/error state
    /// without blocking the UI thread.
    pub(super) fn bind(&mut self, session: Option<&Arc<Session>>) {
        let next = session.map(Arc::downgrade).unwrap_or_default();
        let dangling_reset = session.is_none()
            && (self.process.is_some()
                || self.writable
                || self.allow_scripts
                || !self.active.is_empty()
                || !self.errors.is_empty()
                || !self.symbols.is_empty()
                || self.pending.is_some());
        if !self.session.ptr_eq(&next) || dangling_reset {
            self.session = next;
            self.process = session.map(|s| s.process().clone());
            self.writable = session.is_some_and(|s| s.is_writable());
            self.allow_scripts = false;
            self.active.clear();
            self.errors.clear();
            self.symbols.clear();
            // Dropping the receiver detaches any in-flight worker cleanly without blocking UI.
            self.pending = None;
        }
    }

    pub(super) fn connected(&self) -> bool {
        self.session.upgrade().is_some()
    }

    pub(super) fn writable(&self) -> bool {
        self.session.upgrade().is_some_and(|s| s.is_writable())
    }

    pub(super) fn allow_scripts(&self) -> bool {
        self.allow_scripts && self.writable()
    }

    #[cfg(test)]
    pub(super) fn set_allow_scripts(&mut self, allow: bool) {
        self.allow_scripts = allow && self.writable();
    }

    pub(super) fn can_execute(&self) -> bool {
        self.allow_scripts() && self.pending.is_none()
    }

    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn is_active(&self, key: usize) -> bool {
        self.active.contains(&key)
    }

    pub(super) fn is_running(&self, key: usize) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|job| job.in_flight.contains(&key))
    }

    #[cfg(test)]
    pub(super) fn active_count(&self) -> usize {
        self.active.len()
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
    pub(super) fn remap(&mut self, table: &Table) {
        let present: BTreeSet<usize> = table.entries.iter().map(Entry::key).collect();
        self.active.retain(|k| present.contains(k));
        self.errors.retain(|k, _| present.contains(k));
    }

    /// Re-key active/error/in-flight state when a table is re-parsed in place
    /// (e.g. `save_copy`), mirroring `Watches::rekey`.
    pub(super) fn rekey(&mut self, old_keys: &[usize], table: &Table) {
        let key_map: BTreeMap<usize, usize> = old_keys
            .iter()
            .copied()
            .zip(table.entries.iter().map(Entry::key))
            .collect();
        self.active = self
            .active
            .iter()
            .filter_map(|k| key_map.get(k).copied())
            .collect();
        self.errors = std::mem::take(&mut self.errors)
            .into_iter()
            .filter_map(|(k, msg)| key_map.get(&k).copied().map(|nk| (nk, msg)))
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
        let root_key = entry.key();
        let enable = !self.active.contains(&root_key);
        let steps = if enable {
            plan_activate_steps(table, &self.active, index)
        } else {
            plan_deactivate_steps(table, &self.active, index)
        };
        if steps.is_empty() {
            return Ok(());
        }

        let in_flight: BTreeSet<usize> = steps.iter().map(|s| s.key).collect();
        let key_remap: BTreeMap<usize, usize> = steps.iter().map(|s| (s.key, s.key)).collect();
        for &key in &in_flight {
            self.errors.remove(&key);
        }

        let needs_table_snapshot = steps
            .iter()
            .any(|s| s.script.as_deref().is_some_and(Script::has_lua));
        let table_snapshot = needs_table_snapshot.then(|| table.clone());
        let symbols = self.symbols.clone();
        let (tx, rx) = mpsc::channel();
        let worker_ctx = ctx.clone();

        let spawned = thread::Builder::new()
            .name("script-runner".into())
            .spawn(move || {
                let outcome = execute_transaction(
                    root_key,
                    enable,
                    &steps,
                    symbols,
                    |step, phase_enable, syms| {
                        run_live_step(&session, table_snapshot.as_ref(), step, phase_enable, syms)
                    },
                );
                let _ = tx.send(outcome);
                worker_ctx.request_repaint();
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
                self.errors
                    .insert(root_key, format!("Could not start script worker: {err}"));
                Err("Could not start script worker")
            }
        }
    }

    /// Poll any in-flight background script job. Returns `true` when a job
    /// completes so callers can refresh watches/visible memory.
    pub(super) fn poll(&mut self, ctx: &Context, table: &Table, collapsed: &mut [bool]) -> bool {
        let Some(job) = &self.pending else {
            return false;
        };
        match job.rx.try_recv() {
            Ok(outcome) => {
                let job = self.pending.take().unwrap();
                self.apply_outcome(outcome, &job.key_remap, table, collapsed);
                ctx.request_repaint();
                true
            }
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(POLL_INTERVAL);
                false
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                let job = self.pending.take().unwrap();
                self.errors.insert(
                    job.root_key,
                    tr("Script worker stopped unexpectedly").into(),
                );
                ctx.request_repaint();
                true
            }
        }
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
                self.active.insert(key);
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
            self.errors.insert(key, msg);
        }
    }

    /// Inspector header opt-in toggle (`"Allow scripts"` / `"Consenti script"`).
    pub(super) fn header_controls(&mut self, ui: &mut Ui) {
        if !self.connected() {
            return;
        }
        let writable = self.writable();
        ui.horizontal_wrapped(|ui| {
            let mut allow = self.allow_scripts && writable;
            let resp = ui
                .add_enabled(
                    writable && self.pending.is_none(),
                    egui::Checkbox::new(&mut allow, tr("Allow scripts")),
                )
                .on_hover_text(tr(
                    "Allow executing Auto Assembler and Lua scripts on the connected process",
                ))
                .on_disabled_hover_text(if !writable {
                    tr("Enable writes on the connected process first")
                } else {
                    tr("Script execution in progress")
                });
            if writable && resp.changed() {
                self.allow_scripts = allow;
            }
            if !writable {
                ui.colored_label(MUTED, tr("Read-only session"));
            } else if self.pending.is_some() {
                ui.spinner();
                ui.colored_label(AMBER, tr("Running script…"));
            } else if self.allow_scripts {
                ui.colored_label(AMBER, tr("Scripts enabled"));
            }
        });
    }

    /// Per-entry activation button, group flag summary, and full error banner in Inspector.
    pub(super) fn entry_controls(&mut self, ui: &mut Ui, table: &Table, index: usize) {
        if !is_toggleable(table, index) {
            return;
        }
        let entry = &table.entries[index];
        let key = entry.key();
        let active = self.is_active(key);
        let running = self.is_running(key);
        let can_toggle = self.can_execute();

        ui.horizontal_wrapped(|ui| {
            let label = if running {
                tr("Running…")
            } else if active {
                tr("Deactivate")
            } else {
                tr("Activate")
            };
            let btn = ui
                .add_enabled(can_toggle, Button::new(label))
                .on_hover_text(if active {
                    tr("Deactivate script")
                } else {
                    tr("Activate script")
                })
                .on_disabled_hover_text(self.disabled_hint());
            if btn.clicked() {
                let _ = self.toggle(ui.ctx(), table, index);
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

        if let Some(err) = self.errors.get(&key).cloned() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(
                    Color32::LIGHT_RED,
                    RichText::new(format!("{}: {err}", tr("Script error"))).strong(),
                );
                if ui.small_button(tr("Dismiss")).clicked() {
                    self.clear_error(key);
                }
            });
        }
    }

    /// Compact bottom status bar summary.
    pub(super) fn status(&self, ui: &mut Ui) {
        if self.pending.is_some() {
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
        }
    }
}

fn run_live_step(
    session: &Arc<Session>,
    table_snapshot: Option<&Table>,
    step: &Step,
    enable: bool,
    symbols: &mut BTreeMap<String, u64>,
) -> Result<()> {
    let Some(script) = step.script.as_deref() else {
        return Ok(());
    };
    ensure!(
        session.is_writable(),
        cheat_star::scan::AccessError::ReadOnly
    );
    if !Script::has_lua(script) {
        run_aa_script_session(session, script, enable, WritePolicy::CodePatch, symbols)?;
        Ok(())
    } else {
        let table = table_snapshot.context("Missing table snapshot for Lua script")?;
        let id = step.id.trim().parse::<u32>().with_context(|| {
            format!(
                "Entry '{}' requires a numeric ID for Lua execution",
                step.description
            )
        })?;
        let selector = RecordSelector {
            id,
            entry: Some(step.index),
        };
        let run = table.run_lua_selected(LuaSession {
            id: Some(selector),
            live: Some(session.as_ref()),
            timeout: Some(LUA_TIMEOUT),
            phase: Some(enable),
            write_policy: Some(WritePolicy::CodePatch),
            symbols: Some(symbols),
            ..Default::default()
        })?;
        *symbols = run.symbols;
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
}
