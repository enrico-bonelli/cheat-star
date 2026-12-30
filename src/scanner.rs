mod classes;
mod controls;
#[cfg(test)]
mod flow;
mod keyboard;
mod pointers;
mod range;
mod speed;
mod visible;
use super::{ACCENT, AMBER, INK, MUTED, watch};
use crate::desktop::i18n::tr;
use crate::terminal::mcp::window::Found;
use anyhow::{Context, Result};
use cheat_star::Record;
use cheat_star::scan::{
    AccessMode, Filter, Kind, Process, Progress, ScanOptions, Session, Snapshot, WatchAccess,
    WritePolicy,
};
use eframe::egui::{self, Button, Color32, RichText, ScrollArea, TextEdit, Ui, vec2};
use std::collections::{BTreeSet, VecDeque};
use std::{
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Mode {
    #[default]
    Exact,
    Between,
    Changed,
    Unchanged,
    Increased,
    Decreased,
}

impl Mode {
    fn title(self) -> &'static str {
        match self {
            Self::Exact => tr("Exact"),
            Self::Between => tr("Between"),
            Self::Changed => tr("Changed"),
            Self::Unchanged => tr("Unchanged"),
            Self::Increased => tr("Increased"),
            Self::Decreased => tr("Decreased"),
        }
    }

    fn filter(self, kind: Kind, input: &str, high: &str, rounded: bool) -> Result<Filter> {
        Ok(match self {
            Self::Exact if rounded && matches!(kind, Kind::F32 | Kind::F64) => {
                Filter::rounded(kind, input)?
            }
            Self::Exact => Filter::exact(kind, input)?,
            Self::Between => Filter::between(kind, input, high)?,
            Self::Changed => Filter::Changed,
            Self::Unchanged => Filter::Unchanged,
            Self::Increased => Filter::Increased,
            Self::Decreased => Filter::Decreased,
        })
    }
}

struct Job {
    session: Arc<Session>,
    progress: Arc<Progress>,
    worker: JoinHandle<Result<Snapshot>>,
    started: Instant,
    first: bool,
    terms: Terms,
}

struct Terms {
    unknown: bool,
    mode: Mode,
    low: String,
    high: String,
}

struct ResultSet {
    snapshot: Arc<Snapshot>,
    duration: Duration,
    terms: Terms,
    previous_count: Option<usize>,
}

impl Terms {
    fn label(&self) -> String {
        if self.unknown {
            return tr("Unknown").into();
        }
        match self.mode {
            Mode::Exact => format!(
                "{} {}",
                self.mode.title(),
                self.low.chars().take(48).collect::<String>()
            ),
            Mode::Between => localized_format!(
                "{} ≤ value ≤ {}",
                "{} ≤ valore ≤ {}",
                self.low.trim(),
                self.high.trim()
            ),
            _ => self.mode.title().into(),
        }
    }
}

impl ResultSet {
    fn label(&self) -> String {
        format!(
            "{}   ·   {:.2} s",
            self.terms.label(),
            self.duration.as_secs_f32()
        )
    }
}

#[derive(Default)]
struct Selection {
    rows: BTreeSet<usize>,
    anchor: Option<usize>,
    overflow: bool,
}

impl Selection {
    fn toggle(&mut self, index: usize, checked: bool, shift: bool) {
        let start = self.anchor.filter(|_| shift).unwrap_or(index);
        let range = start.min(index)..=start.max(index);
        // Reject the whole gesture instead of silently truncating the batch.
        self.overflow = checked
            && (start.abs_diff(index) >= watch::LIMIT
                || self.rows.len() + start.abs_diff(index) + 1
                    - self.rows.range(range.clone()).count()
                    > watch::LIMIT);
        if self.overflow {
            return;
        }
        if checked {
            self.rows.extend(range);
        } else {
            self.rows.retain(|i| !range.contains(i));
        }
        self.anchor = Some(index);
    }
}

pub(super) enum Transfer {
    Connect,
    Batch(Vec<Record>),
    Single(usize, Record),
}

/// Only non-sensitive controls that make sense without previous results.
#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Preset {
    pub kind: Kind,
    pub between: bool,
    pub unaligned: bool,
    pub limit_mib: usize,
}

impl Default for Preset {
    fn default() -> Self {
        Self {
            kind: Kind::default(),
            between: false,
            unaligned: false,
            limit_mib: 512,
        }
    }
}

impl Preset {
    pub fn validate(&mut self) {
        self.limit_mib = self.limit_mib.clamp(1, 4096);
        self.between &= !self.kind.text();
        self.unaligned &= !self.kind.text() && !matches!(self.kind, Kind::I8 | Kind::U8);
    }
}

#[derive(Default)]
pub(super) struct Scanner {
    pub hidden: bool,
    pub viewer: crate::desktop::memory::Viewer,
    pub watchpoint: crate::desktop::memory::WatchpointWindow,
    pub insn_access: crate::desktop::memory::InstructionAccessWindow,
    pub commonality: crate::desktop::memory::CommonalityWindow,
    pub structure: crate::desktop::memory::StructureWindow,
    pending_watchpoint: Option<(Arc<Session>, u64, WatchAccess, u8)>,
    pub debugger: crate::desktop::memory::DebuggerWindow,
    /// Waits until the watches have left the game.
    pending_breakpoint: Option<(Arc<Session>, u64)>,
    pending_insn_access: Option<(Arc<Session>, u64)>,
    pub(super) visible: visible::VisibleValues,
    picker_open: bool,
    focus_process: bool,
    range: Option<range::RangeSearch>,
    pointers: pointers::PointerScanner,
    speed: speed::Speed,
    classes: classes::Classes,
    last_check: Option<Instant>,
    checking: super::sampling::Pending<()>,
    estimating: super::sampling::Pending<u64>,
    attaching: super::sampling::Pending<Session>,
    switching: Option<(Process, AccessMode)>,
    games: Vec<Process>,
    search: String,
    selected: Option<Process>,
    pub session: Option<Arc<Session>>,
    selection: Selection,
    focus_value: bool,
    pub transfer: Option<Transfer>,
    /// Process chosen in the picker, or `None` inside to disconnect. The app
    /// first settles any script still active in the current one.
    pub requested: Option<Option<Process>>,
    kind: Kind,
    unknown: bool,
    pub(super) limit_mib: Option<usize>,
    estimate: Option<Result<u64>>,
    value: String,
    high: String,
    unaligned: bool,
    /// When `false` (default), Float/Double Exact scans use CE rounded matching.
    exact_float: bool,
    mode: Mode,
    job: Option<Job>,
    results: Option<ResultSet>,
    history: VecDeque<ResultSet>,
    error: Option<String>,
    copied: Option<usize>,
    request_edit: Option<(u64, Kind)>,
}

impl Drop for Scanner {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.progress.cancel();
        }
    }
}

impl Scanner {
    pub fn preset(&self) -> Preset {
        Preset {
            kind: self.kind,
            between: self.mode == Mode::Between,
            unaligned: self.unaligned && self.can_unalign(),
            limit_mib: self.limit_mib.unwrap_or(512),
        }
    }

    pub fn load_preset(&mut self, mut preset: Preset, filter: &str) {
        preset.validate();
        *self = Self::default();
        self.kind = preset.kind;
        self.unaligned = preset.unaligned;
        self.mode = if preset.between {
            Mode::Between
        } else {
            Mode::Exact
        };
        self.limit_mib = Some(preset.limit_mib);
        self.set_filter(filter);
    }

    pub fn set_filter(&mut self, filter: &str) {
        self.search = filter.to_owned();
    }

    pub fn busy(&self) -> bool {
        self.job.is_some() || self.switching.is_some()
    }

    pub fn transferred(&mut self, single: Option<usize>) {
        if let Some(i) = single {
            self.selection.rows.remove(&i);
            self.selection.overflow = false;
            self.selection.anchor = None;
        } else {
            self.selection = Selection::default();
        }
    }

    fn refresh(&mut self) {
        match Process::list() {
            Ok(items) => self.games = items,
            Err(e) => self.error = Some(crate::desktop::i18n::engine(&e)),
        }
    }

    pub(super) fn focus_process(&mut self) {
        self.focus_process = true;
    }

    pub(super) fn take_edit_request(&mut self) -> Option<(u64, Kind)> {
        self.request_edit.take()
    }

    pub fn start_watchpoint(
        &mut self,
        session: Arc<Session>,
        address: u64,
        kind: WatchAccess,
        size: u8,
    ) {
        self.pending_insn_access = None;
        if self.insn_access.is_busy() {
            self.insn_access.stop();
            self.pending_watchpoint = Some((session, address, kind, size));
        } else {
            self.pending_watchpoint = None;
            self.watchpoint.start(session, address, kind, size);
        }
    }

    pub fn start_instruction_access(&mut self, session: Arc<Session>, instruction_address: u64) {
        self.pending_watchpoint = None;
        if self.watchpoint.is_busy() {
            self.watchpoint.stop();
            self.pending_insn_access = Some((session, instruction_address));
        } else {
            self.pending_insn_access = None;
            self.insn_access.start(session, instruction_address);
        }
    }

    pub fn set_breakpoint(&mut self, session: Arc<Session>, address: u64) {
        self.pending_watchpoint = None;
        self.pending_insn_access = None;
        self.watchpoint.stop();
        self.insn_access.stop();
        self.pending_breakpoint = Some((session, address));
    }

    pub fn poll_watchers(&mut self, ctx: &eframe::egui::Context) {
        self.debugger.poll(ctx);
        if self.pending_breakpoint.is_some()
            && !self.watchpoint.is_busy()
            && !self.insn_access.is_busy()
            && let Some((session, address)) = self.pending_breakpoint.take()
        {
            self.debugger.add_breakpoint(session, address);
            ctx.request_repaint();
        }
        self.watchpoint.poll_state(ctx);
        self.insn_access.poll_state(ctx);
        if self.pending_insn_access.is_some()
            && !self.watchpoint.is_busy()
            && let Some((session, addr)) = self.pending_insn_access.take()
        {
            self.insn_access.start(session, addr);
            ctx.request_repaint();
        }
        if self.pending_watchpoint.is_some()
            && !self.insn_access.is_busy()
            && let Some((session, addr, kind, size)) = self.pending_watchpoint.take()
        {
            self.watchpoint.start(session, addr, kind, size);
            ctx.request_repaint();
        }
    }

    pub(super) fn select(&mut self, process: Option<Process>) {
        self.range = None;
        self.pointers.cancel_worker();
        self.last_check = None;
        self.checking.invalidate();
        self.estimating.invalidate();
        self.attaching.invalidate();
        self.switching = None;
        self.session = None;
        self.viewer = Default::default();
        self.pending_breakpoint = None;
        self.debugger.close();
        self.pending_watchpoint = None;
        self.pending_insn_access = None;
        self.watchpoint.close();
        self.insn_access.close();
        self.commonality.reset();
        self.structure.reset();
        self.classes.reset();
        self.visible.invalidate();
        self.results = None;
        self.history.clear();
        self.unknown = false;
        self.estimate = None;
        self.selected = process;
        if self.mode != Mode::Between {
            self.mode = Mode::Exact;
        }
        self.error = None;
        self.copied = None;
        self.selection = Selection::default();
        self.request_edit = None;
        if let Some(proc) = &self.selected {
            match proc.attach() {
                Ok(session) => {
                    self.session = Some(Arc::new(session));
                    self.transfer = Some(Transfer::Connect);
                }
                Err(err) => {
                    self.error = Some(crate::desktop::i18n::engine(&err));
                }
            }
        }
    }

    fn remember(&mut self, previous: ResultSet) {
        // Always allow one undo. Older snapshots compete for a separate budget.
        self.history.push_front(previous);
        let mut budget = 128 * 1024 * 1024usize;
        let mut keep = 1;
        for entry in self.history.iter().skip(1).take(11) {
            let Some(left) = budget.checked_sub(entry.snapshot.estimated_bytes()) else {
                break;
            };
            budget = left;
            keep += 1;
        }
        self.history.truncate(keep);
    }

    fn restore(&mut self, index: usize) {
        if self.job.is_some() || index >= self.history.len() {
            return;
        }
        let set = self.history.drain(..=index).next_back().unwrap();
        self.kind = set.snapshot.kind();
        self.unaligned = set.snapshot.unaligned();
        self.value.clone_from(&set.terms.low);
        self.high.clone_from(&set.terms.high);
        self.mode = set.terms.mode;
        self.unknown = false;
        self.results = Some(set);
        self.error = None;
        self.copied = None;
        self.selection = Selection::default();
    }

    /// The current results and those before them, for an agent.
    pub(super) fn lend(&self) -> (Option<Arc<Snapshot>>, Option<Arc<Snapshot>>) {
        let results = |set: &ResultSet| set.snapshot.clone();
        (
            self.results.as_ref().map(results),
            self.history.front().map(results),
        )
    }

    /// Show a scan of an agent like one of the user.
    pub(super) fn show_found(&mut self, found: Found) -> Result<()> {
        anyhow::ensure!(!self.busy(), "A scan was started in the window meanwhile");
        let previous_count = match &self.results {
            Some(set) if !found.first => Some(set.snapshot.count()),
            _ => None,
        };
        if let Some(previous) = self.results.take() {
            self.remember(previous);
        }
        let mode = match found.filter.as_str() {
            "exact" => Mode::Exact,
            "between" => Mode::Between,
            "unchanged" => Mode::Unchanged,
            "increased" => Mode::Increased,
            "decreased" => Mode::Decreased,
            _ => Mode::Changed,
        };
        self.kind = found.results.kind();
        self.unaligned = found.results.unaligned();
        self.value.clone_from(&found.low);
        self.high.clone_from(&found.high);
        self.mode = mode;
        self.unknown = false;
        self.results = Some(ResultSet {
            snapshot: found.results,
            duration: found.duration,
            terms: Terms {
                unknown: found.filter == "unknown",
                mode,
                low: found.low,
                high: found.high,
            },
            previous_count,
        });
        self.error = None;
        self.copied = None;
        self.selection = Selection::default();
        self.visible.invalidate();
        Ok(())
    }

    pub(super) fn undo_scan(&mut self) -> Result<()> {
        anyhow::ensure!(!self.busy(), "A scan was started in the window meanwhile");
        self.restore(0);
        self.visible.invalidate();
        Ok(())
    }

    /// Something else than this window may have written to the game.
    pub(super) fn game_changed(&mut self) {
        self.visible.invalidate();
        self.speed.read_again();
    }

    fn history_menu(&mut self, ui: &mut Ui) {
        if self.history.is_empty() || self.job.is_some() {
            return;
        }
        ui.menu_button(
            localized_format!("History ({})", "Cronologia ({})", self.history.len()),
            |ui| {
                ui.weak(tr("Restore a scan and discard later steps"));
                let mut selected = None;
                ScrollArea::vertical().max_height(240.).show(ui, |ui| {
                    for (i, set) in self.history.iter().enumerate() {
                        let snap = &set.snapshot;
                        let alignment = if snap.unaligned() {
                            tr(" · unaligned")
                        } else {
                            ""
                        };
                        let text = localized_format!(
                            "{} · {} matches{alignment}\n{}",
                            "{} · {} risultati{alignment}\n{}",
                            tr(snap.kind().name()),
                            snap.count(),
                            set.label()
                        );
                        if ui.add(Button::new(text).wrap()).clicked() {
                            selected = Some(i);
                            ui.close();
                        }
                    }
                });
                if let Some(i) = selected {
                    self.restore(i);
                }
                ui.separator();
                if ui.button(tr("Clear history")).clicked() {
                    self.history.clear();
                    ui.close();
                }
            },
        );
    }

    fn can_unalign(&self) -> bool {
        !self.kind.text() && !matches!(self.kind, Kind::I8 | Kind::U8)
    }

    fn start(&mut self, first: bool) -> Result<()> {
        let process = self.selected.as_ref().context(tr("Select a game first"))?;
        anyhow::ensure!(self.job.is_none(), tr("Scan already running"));
        anyhow::ensure!(
            self.switching.is_none(),
            tr("Switching process access mode")
        );
        anyhow::ensure!(
            first || self.can_refine(),
            tr("Use the same type and alignment for Next scan")
        );
        let mode = if first && self.mode != Mode::Between {
            Mode::Exact
        } else {
            self.mode
        };
        let options = ScanOptions {
            limit_mib: self.limit_mib.unwrap_or(512),
            unaligned: self.unaligned && self.can_unalign(),
        };
        let filter = if first && self.unknown {
            Filter::Unknown(self.kind)
        } else {
            mode.filter(self.kind, &self.value, &self.high, !self.exact_float)?
        };
        let terms = Terms {
            unknown: matches!(filter, Filter::Unknown(_)),
            mode: if matches!(filter, Filter::Unknown(_)) {
                Mode::Changed
            } else {
                mode
            },
            low: self.value.clone(),
            high: self.high.clone(),
        };
        let before = if first {
            None
        } else {
            Some(
                self.results
                    .as_ref()
                    .context(tr("Run a first scan"))?
                    .snapshot
                    .clone(),
            )
        };
        let session = match &self.session {
            Some(s) => s.clone(),
            None if first => Arc::new(process.attach()?),
            None => anyhow::bail!(tr("Run a first scan")),
        };
        let attached = session.clone();
        let progress = Arc::new(Progress::default());
        let control = progress.clone();
        let started = Instant::now();
        let worker = thread::Builder::new()
            .name("value-scan".into())
            .spawn(move || session.scan(before.as_deref(), filter, &control, options))?;
        self.job = Some(Job {
            session: attached,
            progress,
            worker,
            started,
            first,
            terms,
        });
        self.error = None;
        Ok(())
    }

    pub(super) fn change_access(&mut self, ctx: &egui::Context, mode: AccessMode) {
        if self.busy() {
            return;
        }
        if let Some(session) = &self.session {
            self.switching = Some((session.process().clone(), mode));
            self.attaching.invalidate();
            self.poll_attach(ctx);
        }
    }

    pub(super) fn poll_attach(&mut self, ctx: &egui::Context) {
        let Some((process, mode)) = self.switching.clone() else {
            return;
        };
        let Some(result) = self.attaching.poll(ctx, || {
            move || {
                let session = process.attach_mode(mode)?;
                Ok(session.with_write_policy(WritePolicy::PrivateWritable))
            }
        }) else {
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        };
        self.switching = None;
        match result {
            Ok(reattached) => {
                if self
                    .session
                    .as_ref()
                    .is_some_and(|s| s.process() == reattached.process())
                {
                    self.checking.invalidate();
                    self.last_check = None;
                    let session = Arc::new(reattached);
                    self.debugger.access_changed(&session);
                    self.session = Some(session);
                    self.viewer.access_changed();
                    self.pending_breakpoint = None;
                    self.pending_watchpoint = None;
                    self.pending_insn_access = None;
                    self.watchpoint.close();
                    self.insn_access.close();
                    self.visible.invalidate();
                    self.error = None;
                }
            }
            Err(err) => self.error = Some(crate::desktop::i18n::engine(&err)),
        }
    }

    pub fn poll(&mut self, ui: &Ui) {
        self.pointers.poll();
        self.poll_watchers(ui.ctx());
        self.poll_attach(ui.ctx());
        if self.job.is_none()
            && self.switching.is_none()
            && let Some(session) = &self.session
        {
            let interval = Duration::from_secs(1);
            ui.ctx().request_repaint_after(interval);
            if self.last_check.is_none_or(|t| t.elapsed() >= interval)
                && let Some(result) = self.checking.poll(ui.ctx(), || {
                    let session = session.clone();
                    move || session.process().check()
                })
            {
                self.last_check = Some(Instant::now());
                if let Err(e) = result {
                    self.select(None);
                    self.error = Some(format!(
                        "{} · {}",
                        tr("Session expired. Select a process again."),
                        crate::desktop::i18n::engine(&e)
                    ));
                    return;
                }
            }
        }
        let Some(job) = &self.job else { return };
        if !job.worker.is_finished() {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
            return;
        }
        let job = self.job.take().unwrap();
        let outcome = job.worker.join();
        if job.progress.cancelled() {
            self.error = Some(tr("Scan cancelled. Previous results kept.").into());
            return;
        }
        match outcome {
            Ok(Ok(snapshot)) => {
                self.checking.invalidate();
                self.last_check = None;
                self.session = Some(job.session);
                let previous_count = if job.first {
                    None
                } else {
                    self.results.as_ref().map(|s| s.snapshot.count())
                };
                if let Some(previous) = self.results.take() {
                    self.remember(previous);
                }
                self.mode = job.terms.mode;
                self.unknown = false;
                self.results = Some(ResultSet {
                    snapshot: Arc::new(snapshot),
                    duration: job.started.elapsed(),
                    terms: job.terms,
                    previous_count,
                });
                self.copied = None;
                self.selection = Selection::default();
            }
            Ok(Err(err)) => self.error = Some(crate::desktop::i18n::engine(&err)),
            Err(_) => self.error = Some(tr("Scan worker stopped unexpectedly").into()),
        }
    }

    /// The results need one line only, so the table gets their room.
    pub(super) fn nothing_found_yet(&self) -> bool {
        self.results.is_none()
    }

    fn focused_hit(&self) -> Option<usize> {
        let hits = self.results.as_ref()?.snapshot.hits();
        match self.selection.rows.len() {
            1 => self.selection.rows.first().copied(),
            0 if hits.len() == 1 => Some(0),
            0 => self.copied,
            _ => None,
        }
        .filter(|&i| i < hits.len())
    }

    pub(super) fn browse_result(&mut self) {
        if let Some(i) = self.focused_hit()
            && let Some(set) = &self.results
        {
            self.viewer
                .browse(set.snapshot.hits()[i].address, set.snapshot.kind());
        } else {
            self.viewer.open();
        }
    }

    /// Choose, change or leave the game. `room` is the width to use.
    pub(super) fn process_picker(&mut self, ui: &mut Ui, room: f32) {
        ui.horizontal(|ui| {
            if room > 300. || self.session.is_none() {
                ui.strong(tr("Process"));
            }
            let label = self
                .selected
                .as_ref()
                .map(|g| format!("{} · {}", g.name, g.pid))
                .unwrap_or_else(|| tr("Select a game").into());
            let mut selected = None;
            // Without room for its button, the list offers to disconnect.
            let roomy = room > 380.;
            let spare = if self.selected.is_some() && (roomy || self.session.is_none()) {
                170.
            } else if self.session.is_some() && room <= 300. {
                0.
            } else {
                70.
            };
            let width = (room - spare).clamp(96., 300.);
            let mut leave = false;
            ui.add_enabled_ui(self.job.is_none(), |ui| {
                if std::mem::take(&mut self.focus_process) {
                    egui::Popup::open_id(
                        ui.ctx(),
                        ui.make_persistent_id(egui::IdSalt::new("game"))
                            .with("popup"),
                    );
                }
                let result = egui::ComboBox::from_id_salt("game")
                    .width(width)
                    .height(290.)
                    .truncate()
                    .selected_text(&label)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show_ui(ui, |ui| {
                        ui.set_min_width(280.);
                        let enter = ui
                            .horizontal(|ui| {
                                let id = ui.make_persistent_id("process-filter");
                                let enter = ui.memory(|m| m.has_focus(id))
                                    && ui.input_mut(|i| {
                                        i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                                    });
                                let input = ui.add(
                                    TextEdit::singleline(&mut self.search)
                                        .id(id)
                                        .hint_text(tr("Game name or PID"))
                                        .desired_width(186.),
                                );
                                if !self.picker_open {
                                    self.refresh();
                                    crate::desktop::focus_text(&input, &self.search);
                                }
                                if ui.button(tr("Refresh")).clicked() {
                                    self.refresh();
                                }
                                enter
                            })
                            .inner;
                        if self.selected.is_some() && !roomy {
                            leave = ui.button(tr("Disconnect")).clicked();
                            if leave {
                                ui.close();
                            }
                            ui.separator();
                        }
                        let q = self.search.trim().to_lowercase();
                        let mut found = 0;
                        let mut candidate = None;
                        for game in &self.games {
                            if !game.name.to_lowercase().contains(&q)
                                && !game.pid.to_string().contains(&q)
                            {
                                continue;
                            }
                            found += 1;
                            candidate = Some(game);
                            if ui
                                .selectable_label(
                                    self.selected.as_ref() == Some(game),
                                    format!("{}  ·  {}", game.name, game.pid),
                                )
                                .clicked()
                            {
                                selected = Some(game.clone());
                                ui.close();
                            }
                        }
                        if found == 0 {
                            ui.weak(tr("No matching process"));
                        } else if found == 1 && !q.is_empty() {
                            if enter {
                                selected = candidate.cloned();
                                ui.close();
                            }
                            ui.weak(tr("Enter to select this process"));
                        }
                    });
                self.picker_open = result.inner.is_some();
                result.response.on_hover_text(format!("{label} · Ctrl+K"));
            });
            if selected.is_some() && self.selected != selected {
                self.requested = Some(selected);
                self.focus_value = true;
            }
            if let Some(game) = &self.selected {
                if self.session.is_none()
                    && ui
                        .add_enabled(self.job.is_none(), Button::new(tr("Reconnect")))
                        .on_hover_text(tr("Retry attaching to the selected process"))
                        .clicked()
                {
                    match game.attach() {
                        Ok(session) => {
                            self.session = Some(Arc::new(session));
                            self.transfer = Some(Transfer::Connect);
                            self.error = None;
                        }
                        Err(err) => self.error = Some(crate::desktop::i18n::engine(&err)),
                    }
                }
                leave |= roomy
                    && ui
                        .add_enabled(self.job.is_none(), Button::new(tr("Disconnect")))
                        .clicked();
                if leave {
                    self.requested = Some(None);
                }
            }
        });
    }

    pub fn draw(&mut self, panes: &mut crate::desktop::workspace::Row) {
        self.results(&mut panes.list);
        let ui = &mut panes.tools;
        ScrollArea::vertical()
            .id_salt("scanner-options")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.heading(tr("Value scanner"));
                    self.history_menu(ui);
                });
                self.controls(ui);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().button_padding.x = 5.;
                    ui.spacing_mut().item_spacing.x = 5.;
                    if ui
                        .add_enabled(!self.busy(), Button::new(tr("Range scan")))
                        .on_hover_text("AOB · UTF · Float · Bits · Group · Ctrl+R")
                        .clicked()
                    {
                        self.range = Some(Default::default());
                    }
                    if self.session.is_some()
                        && ui
                            .add_enabled(!self.busy(), Button::new(tr("Pointer scan")))
                            .clicked()
                    {
                        self.pointers.open();
                    }
                    if self.session.is_some()
                        && ui
                            .button(tr("Game classes"))
                            .on_hover_text("Unity · Mono · IL2CPP")
                            .clicked()
                    {
                        self.open_classes();
                    }
                    if let Some(session) = &self.session {
                        self.speed.draw(
                            ui,
                            session,
                            self.job.is_none() && self.switching.is_none(),
                        );
                    }
                });
                if let Some(err) = &self.error {
                    ui.colored_label(Color32::LIGHT_RED, err);
                }
            });
    }

    fn results(&mut self, ui: &mut Ui) {
        let Some(set) = &self.results else {
            ui.horizontal(|ui| {
                ui.strong(tr("Scan results"));
                if self.job.is_some() {
                    ui.spinner();
                }
                ui.colored_label(
                    MUTED,
                    if self.job.is_some() {
                        tr("Searching…")
                    } else if self.selected.is_none() {
                        tr("Select a process above to start scanning.")
                    } else {
                        tr("Run First scan to see matching addresses.")
                    },
                );
            });
            return;
        };
        let hits = set.snapshot.hits();
        let total = set.snapshot.count();
        let count = if let Some(prev) = set.previous_count {
            localized_format!("{total} of {prev}", "{total} di {prev}")
        } else if total == 1 {
            tr("1 match").into()
        } else {
            localized_format!("{total} matches", "{total} risultati")
        };
        if set.snapshot.kind() != self.kind || set.snapshot.unaligned() != self.unaligned {
            ui.label(tr(
                "Restore the previous type and alignment to refine, or start a new scan.",
            ));
        }
        if hits.is_empty() && set.snapshot.count() > 0 {
            ui.strong(count);
            ui.label(tr("Snapshot ready. Use Next scan to narrow the results."));
            return;
        }
        if hits.is_empty() {
            ui.label(tr("No matches. Undo or run a new first scan."));
            return;
        }
        let focused = self.focused_hit();
        let record_for = |i: usize| set.snapshot.record(i, String::new());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            ui.spacing_mut().button_padding.x = 6.;
            ui.strong(RichText::new(count).color(ACCENT));
            if ui
                .add_enabled(
                    self.job.is_none() && hits.len() == total && total <= watch::LIMIT,
                    Button::new(tr("All")),
                )
                .on_hover_text(tr("Select all results"))
                .on_disabled_hover_text(tr("Narrow the results to 256 or fewer to select all."))
                .clicked()
            {
                self.selection = Selection {
                    rows: (0..hits.len()).collect(),
                    ..Default::default()
                };
            }
            let selected = self.selection.rows.len();
            let title = if selected == 0 {
                tr("Add result").to_owned()
            } else {
                localized_format!(
                    "Add selected ({selected})",
                    "Aggiungi selezione ({selected})"
                )
            };
            let ready = (selected > 0 || focused.is_some()) && self.job.is_none();
            let mut add = Button::new(title);
            if ready {
                add = add.fill(Color32::from_rgb(28, 85, 81));
            }
            if ui
                .add_enabled(ready, add)
                .on_disabled_hover_text(tr("Select an address or check rows to add them."))
                .clicked()
            {
                if selected == 0
                    && let Some(i) = focused
                {
                    self.transfer = record_for(i).map(|r| Transfer::Single(i, r));
                } else {
                    let rows = self
                        .selection
                        .rows
                        .iter()
                        .copied()
                        .filter_map(record_for)
                        .collect();
                    self.transfer = Some(Transfer::Batch(rows));
                }
            }
            let can_change = focused.is_some() && self.session.is_some() && self.job.is_none();
            let writable = self.session.as_ref().is_some_and(|s| s.is_writable());
            if ui
                .add_enabled(can_change, Button::new(tr("Change value")))
                .on_disabled_hover_text(tr("Select a scan result first"))
                .clicked()
                && let Some(i) = focused
            {
                let at = hits[i].address;
                if writable {
                    self.viewer.edit(at, set.snapshot.kind());
                } else {
                    self.request_edit = Some((at, set.snapshot.kind()));
                }
            }
            if let Some(i) = focused {
                let at = hits[i].address;
                // The compact layout already has the session bar's Memory browser shortcut.
                if ui.available_width() > 480. + if selected != 0 { 70. } else { 0. }
                    && ui.button(tr("Memory browser")).clicked()
                {
                    self.viewer.browse(at, set.snapshot.kind());
                }
            }
            if !self.selection.rows.is_empty() && ui.button(tr("Clear")).clicked() {
                self.selection = Selection::default();
            }
        });
        if self.selection.overflow {
            ui.colored_label(
                Color32::LIGHT_RED,
                tr("Select up to 256 results at a time."),
            );
        }
        let previous = set.previous_count.is_some() && ui.available_width() > 560.;
        let columns = 3 + usize::from(previous);
        ui.horizontal(|ui| {
            ui.add_space(28.);
            ui.columns(columns, |cols| {
                let labels = [
                    Some("Address"),
                    Some("Current"),
                    Some("At scan"),
                    previous.then_some("Previous"),
                ];
                for (col, label) in cols.iter_mut().zip(labels.into_iter().flatten()) {
                    col.add_sized(
                        [col.available_width(), 18.],
                        egui::Label::new(
                            RichText::new(tr(label))
                                .size(12.)
                                .color(if label == "Current" { ACCENT } else { MUTED }),
                        )
                        .halign(egui::Align::Center)
                        .truncate(),
                    );
                }
            });
        });
        let mut start_watch: Option<(Arc<Session>, u64, WatchAccess, u8)> = None;
        ScrollArea::vertical()
            .id_salt("scan-hits")
            .show_rows(ui, 28., hits.len(), |ui, range| {
                self.visible.sample(ui.ctx(),self.session.as_ref(),&set.snapshot,range.clone());
                for index in range {
                    let hit = &hits[index];
                    ui.push_id(index, |ui| {
                        ui.horizontal(|ui| {
                            let mut selected = self.selection.rows.contains(&index);
                            if selected {
                                let rect = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 28.));
                                ui.painter().rect_filled(rect, 4., Color32::from_rgb(25, 55, 62));
                            }
                            if ui.add_enabled(self.job.is_none(), egui::Checkbox::without_text(&mut selected))
                                .on_hover_text(tr("Select for table · Shift+click for a range"))
                                .changed()
                            {
                                self.selection.toggle(index, selected, ui.input(|i| i.modifiers.shift));
                            }
                            ui.columns(columns, |cols| {
                                let addr = format!("{:X}", hit.address);
                                let response = cols[0]
                                    .add_sized(
                                        vec2(cols[0].available_width(), 28.),
                                        Button::selectable(
                                            self.copied == Some(index),
                                            RichText::new(&addr).monospace(),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(localized_format!("{addr} · Click to copy, double-click to add, right-click to browse","{addr} · Clic per copiare, doppio clic per aggiungere, clic destro per esplorare"
                                    ));
                                let hit_menu = |ui: &mut Ui,
                                                viewer: &mut crate::desktop::memory::Viewer,
                                                request_edit: &mut Option<(u64, Kind)>,
                                                transfer: &mut Option<Transfer>,
                                                pointers: &mut pointers::PointerScanner,
                                                start_watch: &mut Option<(Arc<Session>, u64, WatchAccess, u8)>,
                                                session: Option<&Arc<Session>>,
                                                job_none: bool| {
                                    if let Some(session) = session
                                        && ui.button(tr("Change value")).clicked()
                                    {
                                        if session.is_writable() {
                                            viewer.edit(hit.address, set.snapshot.kind());
                                        } else {
                                            *request_edit =
                                                Some((hit.address, set.snapshot.kind()));
                                        }
                                        ui.close();
                                    }
                                    if ui.button(tr("Browse memory")).clicked() {
                                        viewer.browse(hit.address, set.snapshot.kind());
                                        ui.close();
                                    }
                                    if ui.add_enabled(job_none, Button::new(tr("Add to table"))).clicked() {
                                        *transfer = record_for(index).map(|r| Transfer::Single(index, r));
                                        ui.close();
                                    }
                                    if ui.button(tr("Find pointers to address")).clicked() {
                                        pointers.open_for(hit.address, set.snapshot.kind());
                                        ui.close();
                                    }
                                    if let Some(session) = session {
                                        let size = crate::desktop::memory::watch_size_for_kind(
                                            hit.address,
                                            set.snapshot.kind(),
                                        );
                                        if ui.button(tr("Find what writes to this address")).clicked() {
                                            *start_watch = Some((
                                                Arc::clone(session),
                                                hit.address,
                                                WatchAccess::Write,
                                                size,
                                            ));
                                            ui.close();
                                        }
                                        if ui.button(tr("Find what accesses this address")).clicked() {
                                            *start_watch = Some((
                                                Arc::clone(session),
                                                hit.address,
                                                WatchAccess::ReadWrite,
                                                size,
                                            ));
                                            ui.close();
                                        }
                                    }
                                };
                                response.context_menu(|ui| {
                                    hit_menu(
                                        ui,
                                        &mut self.viewer,
                                        &mut self.request_edit,
                                        &mut self.transfer,
                                        &mut self.pointers,
                                        &mut start_watch,
                                        self.session.as_ref(),
                                        self.job.is_none(),
                                    );
                                });
                                if response.clicked() {
                                    if response.double_clicked() && self.job.is_none() {
                                        self.transfer = record_for(index).map(|r| Transfer::Single(index, r));
                                    } else {
                                        cols[0].ctx().copy_text(addr);
                                        self.copied = Some(index);
                                    }
                                }
                                let (before, now) = set.snapshot.display(index);
                                let current = self.visible.value(index);
                                let editable = self.session.as_ref().is_some_and(|s| s.is_writable());
                                let val_resp = visible::button(&mut cols[1], current, &now, editable);
                                val_resp.context_menu(|ui| {
                                    hit_menu(
                                        ui,
                                        &mut self.viewer,
                                        &mut self.request_edit,
                                        &mut self.transfer,
                                        &mut self.pointers,
                                        &mut start_watch,
                                        self.session.as_ref(),
                                        self.job.is_none(),
                                    );
                                });
                                if val_resp.clicked() {
                                    self.copied = Some(index);
                                    if val_resp.double_clicked() {
                                        if editable {
                                            self.viewer.edit(hit.address, set.snapshot.kind());
                                        } else if self.session.is_some() {
                                            self.request_edit =
                                                Some((hit.address, set.snapshot.kind()));
                                        }
                                    }
                                }
                                for (col, text) in cols[2..3+usize::from(previous)].iter_mut().zip([now, before]) {
                                    let shown = text.replace(['\r', '\n'], " ");
                                    if col
                                        .add_sized(
                                            vec2(col.available_width(), 28.),
                                            egui::Label::new(RichText::new(shown).monospace())
                                                .halign(egui::Align::Center)
                                                .truncate()
                                                .sense(egui::Sense::click()),
                                        )
                                        .on_hover_text(text)
                                        .double_clicked()
                                        && self.job.is_none()
                                    {
                                        self.transfer = record_for(index).map(|r| Transfer::Single(index, r));
                                    }
                                }
                            });
                        })
                    });
                }
            });
        if let Some((session, addr, access, size)) = start_watch {
            self.start_watchpoint(session, addr, access, size);
        }
    }
}

#[cfg(test)]
mod tests;
