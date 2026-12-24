#[cfg(test)]
mod flow;
mod keyboard;
mod range;
use super::{ACCENT, INK, MUTED, watch};
use crate::i18n::tr;
use anyhow::{Context, Result};
use cheat_star::Record;
use cheat_star::scan::{Filter, Kind, Process, Progress, ScanOptions, Session, Snapshot};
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

    fn filter(self, kind: Kind, input: &str, high: &str) -> Result<Filter> {
        Ok(match self {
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
    pub viewer: crate::memory::Viewer,
    picker_open: bool,
    focus_process: bool,
    range: Option<range::RangeSearch>,
    last_check: Option<Instant>,
    games: Vec<Process>,
    search: String,
    selected: Option<Process>,
    pub session: Option<Arc<Session>>,
    selection: Selection,
    focus_value: bool,
    pub transfer: Option<Transfer>,
    kind: Kind,
    unknown: bool,
    pub(super) limit_mib: Option<usize>,
    estimate: Option<u64>,
    value: String,
    high: String,
    unaligned: bool,
    mode: Mode,
    job: Option<Job>,
    results: Option<ResultSet>,
    history: VecDeque<ResultSet>,
    error: Option<String>,
    copied: Option<u64>,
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
        self.job.is_some()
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
            Err(e) => self.error = Some(crate::i18n::engine(&e)),
        }
    }

    fn select(&mut self, process: Option<Process>) {
        self.range = None;
        self.last_check = None;
        self.session = None;
        self.viewer = Default::default();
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
            mode.filter(self.kind, &self.value, &self.high)?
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

    pub fn poll(&mut self, ui: &Ui) {
        if self.job.is_none()
            && let Some(session) = &self.session
        {
            let interval = Duration::from_secs(1);
            ui.ctx().request_repaint_after(interval);
            if self.last_check.is_none_or(|t| t.elapsed() >= interval) {
                self.last_check = Some(Instant::now());
                if let Err(e) = session.process().check() {
                    self.select(None);
                    self.error = Some(format!(
                        "{} · {}",
                        tr("Session expired. Select a process again."),
                        crate::i18n::engine(&e)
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
            Ok(Err(err)) => self.error = Some(crate::i18n::engine(&err)),
            Err(_) => self.error = Some(tr("Scan worker stopped unexpectedly").into()),
        }
    }

    fn process_picker(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.strong(tr("Process"));
            let label = self
                .selected
                .as_ref()
                .map(|g| format!("{} · {}", g.name, g.pid))
                .unwrap_or_else(|| tr("Select a game").into());
            let mut selected = None;
            let spare = if self.selected.is_some() { 192. } else { 0. };
            let width = (ui.available_width() - spare).clamp(110., 330.);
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
                                    crate::focus_text(&input, &self.search);
                                }
                                if ui.button(tr("Refresh")).clicked() {
                                    self.refresh();
                                }
                                enter
                            })
                            .inner;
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
                self.select(selected);
                self.focus_value = true;
            }
            if self.selected.is_some() {
                if self.session.is_none()
                    && ui
                        .add_enabled(self.job.is_none(), Button::new(tr("Use for table")))
                        .clicked()
                {
                    match self.selected.as_ref().unwrap().attach() {
                        Ok(session) => {
                            self.session = Some(Arc::new(session));
                            self.transfer = Some(Transfer::Connect);
                            self.error = None;
                        }
                        Err(err) => self.error = Some(crate::i18n::engine(&err)),
                    }
                }
                if self.session.is_some()
                    && ui
                        .button(tr("Memory"))
                        .on_hover_text(tr("Open memory viewer · Ctrl+M"))
                        .clicked()
                {
                    self.viewer.open();
                }
                if ui
                    .add_enabled(self.job.is_none(), Button::new(tr("Disconnect")))
                    .clicked()
                {
                    self.select(None);
                }
            }
        });
    }

    pub fn draw(&mut self, panes: &mut crate::workspace::Row, live: &super::Live) {
        let ui = &mut panes.list;
        self.process_picker(ui);
        ui.separator();
        self.results(ui, live);
        let ui = &mut panes.tools;
        ScrollArea::vertical()
            .id_salt("scanner-options")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.heading(tr("Value scanner"));
                    if self.history.is_empty() || ui.available_width() > 188. {
                        ui.colored_label(ACCENT, tr("Read only"));
                    }
                    self.history_menu(ui);
                });
                self.controls(ui);
                if ui
                    .add_enabled(!self.busy(), Button::new(tr("Range scan")))
                    .on_hover_text("AOB · UTF · Float · Bits · Ctrl+R")
                    .clicked()
                {
                    self.range = Some(Default::default());
                }
                if let Some(err) = &self.error {
                    ui.colored_label(Color32::LIGHT_RED, crate::i18n::diagnostic(err));
                }
            });
    }

    fn snapshot_limit(&mut self, ui: &mut Ui) {
        if self.unknown
            && self.estimate.is_none()
            && let Some(game) = &self.selected
        {
            self.estimate = game.coverage_mib().ok();
        }
        ui.label(tr("Limit"));
        ui.add(
            egui::DragValue::new(self.limit_mib.get_or_insert(512))
                .range(1..=4096)
                .suffix(" MiB")
                .speed(32.),
        )
        .on_hover_text(tr(
            "MiB of address space per snapshot. Undo and the current search may coexist.",
        ));
        if !self.unknown {
            ui.small(tr("of matching pages"));
        } else if let Some(size) = self.estimate {
            if size > 4096 {
                ui.colored_label(
                    Color32::LIGHT_RED,
                    localized_format!(
                        "{size} MiB exceeds the limit. Use an exact value.",
                        "{size} MiB oltre il limite. Usa un valore esatto."
                    ),
                );
            } else if size > self.limit_mib.unwrap_or(512) as u64 {
                let suggested = size.next_multiple_of(256) as usize;
                if ui
                    .button(localized_format!(
                        "Use {suggested} MiB",
                        "Usa {suggested} MiB"
                    ))
                    .on_hover_text(localized_format!(
                        "{size} MiB mapped at selection",
                        "{size} MiB mappati alla selezione"
                    ))
                    .clicked()
                {
                    self.limit_mib = Some(suggested);
                    self.error = None;
                }
            } else {
                ui.small(localized_format!(
                    "~{size} MiB mapped",
                    "~{size} MiB mappati"
                ));
            }
        }
    }

    pub fn focus_value(&mut self) {
        if self.job.is_none() {
            self.hidden = false;
            self.unknown = false;
            if self.mode != Mode::Between {
                self.mode = Mode::Exact;
            }
            self.focus_value = true;
        }
    }

    fn can_refine(&self) -> bool {
        !self.unknown
            && self.results.as_ref().is_some_and(|s| {
                s.snapshot.count() > 0
                    && s.snapshot.kind() == self.kind
                    && s.snapshot.unaligned() == (self.unaligned && self.can_unalign())
            })
    }

    fn controls(&mut self, ui: &mut Ui) {
        if let Some(job) = &self.job {
            ui.label(job.terms.label());
            ui.horizontal(|ui| {
                ui.add(
                    egui::ProgressBar::new(job.progress.fraction())
                        .show_percentage()
                        .desired_width(ui.available_width() - 88.),
                );
                if ui.button(tr("Cancel")).clicked() {
                    job.progress.cancel();
                }
            });
            return;
        }
        if !self.can_refine() && self.mode != Mode::Between {
            self.mode = Mode::Exact;
        }
        let previous = self.kind;
        ui.horizontal(|ui| {
            let width = ui.available_width() - 108.;
            crate::kind_picker(ui, "type", &mut self.kind, width);
            if previous != self.kind {
                self.unknown = false;
                if !self.can_unalign() {
                    self.unaligned = false;
                }
                self.estimate = None;
                self.mode = Mode::Exact;
                self.error = None;
            }
            ui.add_enabled_ui(!self.unknown, |ui| {
                egui::ComboBox::from_id_salt("filter")
                    .width(99.)
                    .selected_text(self.mode.title())
                    .show_ui(ui, |ui| {
                        for mode in [
                            Mode::Exact,
                            Mode::Between,
                            Mode::Changed,
                            Mode::Unchanged,
                            Mode::Increased,
                            Mode::Decreased,
                        ] {
                            if (!self.can_refine() && !matches!(mode, Mode::Exact | Mode::Between))
                                || self.kind.text()
                                    && matches!(
                                        mode,
                                        Mode::Between | Mode::Increased | Mode::Decreased
                                    )
                            {
                                continue;
                            }
                            ui.selectable_value(&mut self.mode, mode, mode.title());
                        }
                    })
                    .response
                    .on_hover_text(tr(
                        "Choose Exact or Between for a first scan, or narrow existing matches",
                    ));
            });
        });
        let focus = std::mem::take(&mut self.focus_value);
        let compare = !matches!(self.mode, Mode::Exact | Mode::Between);
        let submit = if compare || self.unknown {
            let hint = if self.unknown {
                tr("Capture a baseline, then change the value in game.")
            } else {
                tr("Compare with the last scan. No value needed.")
            };
            ui.add(egui::Label::new(RichText::new(hint).small().color(MUTED)).truncate())
                .on_hover_text(hint);
            false
        } else if self.mode == Mode::Between {
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 42.) * 0.5;
                let lo = ui.add(
                    TextEdit::singleline(&mut self.value)
                        .hint_text(tr("Minimum"))
                        .desired_width(width),
                );
                if focus {
                    crate::focus_text(&lo, &self.value);
                }
                ui.label(tr("to"));
                let hi = ui.add(
                    TextEdit::singleline(&mut self.high)
                        .hint_text(tr("Maximum"))
                        .desired_width(width),
                );
                (lo.lost_focus() || hi.lost_focus())
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
            })
            .inner
        } else {
            let input = ui
                .add(
                    TextEdit::singleline(&mut self.value)
                        .hint_text(match self.kind.fixed_decimals() {
                            Some(3) => tr("Exact value · e.g. 1.125"),
                            Some(_) => tr("Exact value · e.g. 1.00025"),
                            None if self.kind.text() => tr("Search text"),
                            None => tr("Exact value"),
                        })
                        .desired_width(f32::INFINITY),
                )
                .on_hover_text(tr("Focus value · Ctrl+L"));
            if focus {
                crate::focus_text(&input, &self.value);
            }
            input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
        };
        ui.horizontal_wrapped(|ui| {
            if !self.kind.text() {
                if ui
                    .checkbox(&mut self.unknown, tr("Unknown initial value"))
                    .changed()
                {
                    self.estimate = None;
                    self.error = None;
                    self.mode = Mode::Exact;
                }
                if self.can_unalign()
                    && ui
                        .checkbox(&mut self.unaligned, tr("Unaligned"))
                        .on_hover_text(tr(
                            "Check every byte. This may find more results and take longer.",
                        ))
                        .changed()
                {
                    if !self.can_refine() && self.mode != Mode::Between {
                        self.mode = Mode::Exact;
                    }
                    self.error = None;
                }
            } else {
                ui.small(tr("Case sensitive"));
            }
        });
        let can_refine = self.can_refine();
        ui.horizontal_wrapped(|ui| {
            let enabled = self.selected.is_some();
            let action = |title: &'static str, primary: bool| {
                if primary {
                    Button::new(RichText::new(tr(title)).color(INK).strong()).fill(ACCENT)
                } else {
                    Button::new(tr(title))
                }
            };
            let first = ui
                .add_enabled(enabled && !compare, action("First scan", !can_refine))
                .on_hover_text(tr(
                    "Start over with an exact value, inclusive interval or unknown value",
                ))
                .on_disabled_hover_text(if compare {
                    tr("Choose Exact, Between or Unknown to start over.")
                } else {
                    tr("Select a game first")
                })
                .clicked();
            let next = ui
                .add_enabled(can_refine, action("Next scan", can_refine))
                .on_hover_text(tr("Filter the previous results"))
                .clicked();
            if enabled
                && (first || next || (submit && !focus))
                && let Err(e) = self.start(first || !can_refine)
            {
                self.error = Some(crate::i18n::engine(&e));
            }
            if ui
                .add_enabled(
                    !self.history.is_empty() && self.job.is_none(),
                    Button::new(tr("Undo")),
                )
                .clicked()
            {
                self.restore(0);
            }
        });
        if self.unknown || self.mode == Mode::Between {
            ui.horizontal_wrapped(|ui| self.snapshot_limit(ui));
        }
        if let Some(set) = &self.results {
            ui.separator();
            ui.colored_label(
                MUTED,
                format!(
                    "{}{}   ·   {}",
                    tr(set.snapshot.kind().name()),
                    if set.snapshot.unaligned() {
                        tr(" · unaligned")
                    } else {
                        ""
                    },
                    set.label()
                ),
            );
            if set.snapshot.skipped_bytes > 0 {
                ui.small(localized_format!(
                    "{} bytes skipped",
                    "{} byte ignorati",
                    set.snapshot.skipped_bytes
                ));
            }
            if set.snapshot.lost > 0 {
                ui.small(localized_format!(
                    "{} inaccessible",
                    "{} inaccessibili",
                    set.snapshot.lost
                ));
            }
        }
        if self.job.is_some() {
            ui.ctx().request_repaint();
        }
    }

    fn results(&mut self, ui: &mut Ui, live: &super::Live) {
        let Some(set) = &self.results else {
            ui.strong(tr("Scan results"));
            ui.add_space((ui.available_height() * 0.32).max(0.));
            ui.vertical_centered(|ui| {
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
        let labels = self
            .selected
            .as_ref()
            .filter(|_| matches!(set.snapshot.kind(), Kind::I32 | Kind::U32))
            .and_then(|process| live.labels_for(process));
        let record_for = |i: usize| {
            let name = labels
                .and_then(|(monitor, nation)| monitor.resource_at(nation, hits[i].address))
                .unwrap_or_default()
                .to_owned();
            set.snapshot.record(i, name)
        };
        ui.horizontal_wrapped(|ui| {
            ui.strong(count);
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
            let title = localized_format!(
                "Add selected ({})",
                "Aggiungi selezione ({})",
                self.selection.rows.len()
            );
            if ui
                .add_enabled(
                    !self.selection.rows.is_empty() && self.job.is_none(),
                    Button::new(title),
                )
                .clicked()
            {
                let rows = self
                    .selection
                    .rows
                    .iter()
                    .copied()
                    .filter_map(record_for)
                    .collect();
                self.transfer = Some(Transfer::Batch(rows));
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
        let columns = if labels.is_some() { 4 } else { 3 };
        ui.horizontal(|ui| {
            ui.add_space(28.);
            ui.columns(columns, |cols| {
                for (col, label) in cols.iter_mut().zip([
                    tr("Address"),
                    tr("Previous"),
                    tr("At scan"),
                    tr("Resource"),
                ]) {
                    col.colored_label(MUTED, RichText::new(label).size(12.));
                }
            });
        });
        ScrollArea::vertical()
            .id_salt("scan-hits")
            .show_rows(ui, 28., hits.len(), |ui, range| {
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
                                            self.copied == Some(hit.address),
                                            RichText::new(&addr).monospace(),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(localized_format!("{addr} · Click to copy, double-click to add, right-click to browse","{addr} · Clic per copiare, doppio clic per aggiungere, clic destro per esplorare"
                                    ));
                                response.context_menu(|ui| {
                                    if ui.button(tr("Browse memory")).clicked() {
                                        self.viewer.browse(hit.address, set.snapshot.kind());
                                        ui.close();
                                    }
                                });
                                if response.clicked() {
                                    if response.double_clicked() && self.job.is_none() {
                                        self.transfer = record_for(index).map(|r| Transfer::Single(index, r));
                                    } else {
                                        cols[0].ctx().copy_text(addr);
                                        self.copied = Some(hit.address);
                                    }
                                }
                                let (before, now) = set.snapshot.display(index);
                                for (col, text) in cols[1..3].iter_mut().zip([before, now]) {
                                    let shown = text.replace(['\r', '\n'], " ");
                                    if col
                                        .add_sized(
                                            vec2(col.available_width(), 28.),
                                            egui::Label::new(RichText::new(shown).monospace())
                                                .halign(egui::Align::Min)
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
                                if let Some((monitor, nation)) = labels
                                    && let Some(resource) = monitor.resource_at(nation, hit.address)
                                {
                                    cols[3].colored_label(ACCENT, resource);
                                }
                            });
                        })
                    });
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
        sync::atomic::AtomicI32,
    };

    #[test]
    fn project_preset_restores_controls_without_private_session_data() {
        let mut scanner = Scanner::default();
        scanner.load_preset(
            Preset {
                kind: Kind::I32,
                between: true,
                unaligned: true,
                limit_mib: 124,
            },
            "private-process",
        );
        scanner.value = "private-low".into();
        scanner.high = "private-high".into();
        let preset = scanner.preset();
        assert!(!serde_json::to_string(&preset).unwrap().contains("private"));
        scanner.load_preset(preset, "game");
        scanner.select(None);
        assert!(scanner.preset() == preset);
        assert_eq!(scanner.search, "game");
        assert!(scanner.value.is_empty() && scanner.high.is_empty());
        assert!(scanner.selected.is_none() && scanner.session.is_none());
        scanner.load_preset(
            Preset {
                kind: Kind::Utf8,
                limit_mib: 9999,
                ..preset
            },
            "",
        );
        assert!(scanner.mode == Mode::Exact && !scanner.unaligned);
        assert_eq!(scanner.limit_mib, Some(4096));
    }

    fn render(scanner: &mut Scanner, ctx: &egui::Context) {
        ctx.run_ui(Default::default(), |ui| {
            scanner.poll(ui);
            let mut panes = crate::workspace::Workspace::default().panes(ui, true);
            scanner.draw(panes.scan.as_mut().unwrap(), &super::super::Live::default())
        })
        .textures_delta
        .clear();
    }

    fn finish(scanner: &mut Scanner, ctx: &egui::Context) {
        let start = Instant::now();
        while scanner.job.is_some() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "Worker did not finish"
            );
            render(scanner, ctx);
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn shift_range_preserves_other_checks_and_rejects_oversized_batches() {
        let mut selection = Selection::default();
        selection.toggle(2, true, false);
        selection.toggle(9, true, false);
        selection.toggle(5, true, true);
        assert_eq!(selection.rows, BTreeSet::from([2, 5, 6, 7, 8, 9]));
        selection.toggle(8, false, true);
        assert_eq!(selection.rows, BTreeSet::from([2, 9]));
        selection.toggle(20, true, false);
        selection.toggle(20 + watch::LIMIT - 3, true, true);
        assert_eq!(selection.rows.len(), watch::LIMIT);
        selection.toggle(200_000, true, true);
        assert!(selection.overflow && !selection.rows.contains(&200_000));
        selection.toggle(10, true, false);
        assert!(selection.overflow && !selection.rows.contains(&10));
        selection.toggle(9, false, false);
        assert!(!selection.overflow && !selection.rows.contains(&9));
    }

    #[test]
    fn keyboard_chooses_one_process_then_selects_the_value_without_scanning() {
        use crate::tests::{click, frame, shortcut};
        use egui::{Event, Key, Modifiers};
        let ctx = egui::Context::default();
        crate::style(&ctx);
        let mut app = crate::App::default();
        frame(&ctx, &mut app, vec![]);
        let mut child = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
        click(&ctx, &mut app, "Select a game");
        frame(&ctx, &mut app, vec![]);
        let pid = child.id();
        app.scanner.games.retain(|p| p.pid == pid);
        assert!(!app.scanner.games.is_empty());
        app.scanner.games.push(app.scanner.games[0].clone());
        frame(&ctx, &mut app, vec![Event::Text(pid.to_string())]);
        shortcut(&ctx, &mut app, Key::Enter, Modifiers::NONE);
        assert!(app.scanner.selected.is_none());
        app.scanner.games.pop();
        shortcut(&ctx, &mut app, Key::Enter, Modifiers::NONE);
        assert_eq!(app.scanner.selected.as_ref().unwrap().pid, pid);
        frame(&ctx, &mut app, vec![Event::Text("1234".into())]);
        assert_eq!(app.scanner.value, "1234");
        app.scanner.hidden = true;
        app.scanner.unknown = true;
        shortcut(&ctx, &mut app, Key::L, Modifiers::COMMAND);
        frame(&ctx, &mut app, vec![Event::Text("567".into())]);
        assert_eq!(app.scanner.value, "567");
        assert!(!app.scanner.hidden && !app.scanner.unknown);
        assert!(app.scanner.job.is_none() && app.scanner.session.is_none());
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn interval_controls_and_history_restore_the_completed_scan() {
        use crate::tests::{click, frame, label};
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "scanner::tests::worker_cancel_and_failed_scan_keep_results",
                "--nocapture",
            ])
            .env("CHEAT_STAR_WORKER_FIXTURE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let address = lines
            .by_ref()
            .map(Result::unwrap)
            .find_map(|s| s.strip_prefix("ready ").and_then(|v| v.parse::<u64>().ok()))
            .unwrap();
        let ctx = egui::Context::default();
        crate::style(&ctx);
        let mut app = crate::App::default();
        app.scanner.select(
            Process::list()
                .unwrap()
                .into_iter()
                .find(|p| p.pid == child.id()),
        );
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Exact");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Between");
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Minimum").is_some() && label(&out, "Maximum").is_some());
        click(&ctx, &mut app, "Unaligned");
        app.scanner.value = "552310084".into();
        app.scanner.high = "552310086".into();
        click(&ctx, &mut app, "First scan");
        finish(&mut app.scanner, &ctx);
        let first = app.scanner.results.as_ref().unwrap().snapshot.clone();
        assert!(first.unaligned() && first.hits().iter().any(|h| h.address == address));
        click(&ctx, &mut app, "All");
        assert_eq!(app.scanner.selection.rows.len(), first.count());
        let full = crate::EXAMPLE.replace("<ID>10", "<ID>4294967295");
        app.doc = Some(crate::Editor::new(
            cheat_star::Table::parse(full.clone()).unwrap(),
            None,
        ));
        click(&ctx, &mut app, &format!("Add selected ({})", first.count()));
        assert!(app.error.is_some());
        assert_eq!(app.scanner.selection.rows.len(), first.count());
        assert_eq!(app.doc.take().unwrap().table.to_xml().unwrap(), full);
        app.error = None;
        click(&ctx, &mut app, "Clear");
        assert!(app.scanner.selection.rows.is_empty());
        click(&ctx, &mut app, "Unaligned");
        assert!(!app.scanner.can_refine());
        click(&ctx, &mut app, "Unaligned");
        assert!(app.scanner.can_refine());
        app.scanner.value = "552310085".into();
        app.scanner.high = "552310085".into();
        click(&ctx, &mut app, "Next scan");
        finish(&mut app.scanner, &ctx);
        assert_eq!(app.scanner.history.len(), 1);
        let second = app.scanner.results.as_ref().unwrap().snapshot.clone();
        assert!(second.hits().iter().any(|h| h.address == address));
        app.scanner.high = "1".into();
        assert!(app.scanner.start(false).is_err());
        assert_eq!(app.scanner.history.len(), 1);
        assert!(Arc::ptr_eq(
            &second,
            &app.scanner.results.as_ref().unwrap().snapshot
        ));
        app.scanner.mode = Mode::Exact;
        app.scanner.unaligned = false;
        app.scanner.start(true).unwrap();
        finish(&mut app.scanner, &ctx);
        assert_eq!(app.scanner.history.len(), 2);
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "History (2)");
        frame(&ctx, &mut app, vec![]);
        let item = format!(
            "{} · {} matches · unaligned\n{}",
            first.kind().name(),
            first.count(),
            app.scanner.history[1].label()
        );
        click(&ctx, &mut app, &item);
        assert!(app.scanner.history.is_empty());
        assert!(app.scanner.unaligned && app.scanner.mode == Mode::Between);
        assert_eq!(app.scanner.value, "552310084");
        assert_eq!(app.scanner.high, "552310086");
        assert!(Arc::ptr_eq(
            &first,
            &app.scanner.results.as_ref().unwrap().snapshot
        ));
        app.scanner.mode = Mode::Unchanged;
        for _ in 0..13 {
            app.scanner.start(false).unwrap();
            finish(&mut app.scanner, &ctx);
        }
        assert_eq!(app.scanner.history.len(), 12);
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Undo");
        assert_eq!(app.scanner.history.len(), 11);
        click(&ctx, &mut app, "History (11)");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Clear history");
        assert!(app.scanner.history.is_empty() && app.scanner.results.is_some());
        app.scanner.select(None);
        writeln!(child.stdin.take().unwrap(), "done").unwrap();
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn worker_cancel_and_failed_scan_keep_results() {
        if std::env::var_os("CHEAT_STAR_WORKER_FIXTURE").is_some() {
            let buffer = std::array::from_fn::<_, 64, _>(|i| {
                AtomicI32::new(if i == 16 { 552_310_085 } else { i as i32 })
            });
            let score = &buffer[16];
            let slot = std::sync::atomic::AtomicUsize::new(score.as_ptr() as usize);
            println!("\nready {}", score.as_ptr() as usize);
            println!("{:X}", slot.as_ptr() as usize);
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).unwrap();
            std::hint::black_box((&buffer, &slot));
            return;
        }
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "scanner::tests::worker_cancel_and_failed_scan_keep_results",
                "--nocapture",
            ])
            .env("CHEAT_STAR_WORKER_FIXTURE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let address = lines
            .by_ref()
            .map(Result::unwrap)
            .find_map(|s| s.strip_prefix("ready ").and_then(|v| v.parse::<u64>().ok()))
            .unwrap();
        let slot = lines.next().unwrap().unwrap();
        let ctx = egui::Context::default();
        crate::style(&ctx);
        let mut app = crate::App::default();
        crate::tests::frame(&ctx, &mut app, vec![]);
        crate::tests::click(&ctx, &mut app, "Select a game");
        crate::tests::frame(&ctx, &mut app, vec![]);
        crate::tests::frame(
            &ctx,
            &mut app,
            vec![egui::Event::Text(child.id().to_string())],
        );
        let game = app
            .scanner
            .games
            .iter()
            .find(|p| p.pid == child.id())
            .unwrap();
        let label = format!("{}  ·  {}", game.name, game.pid);
        crate::tests::click(&ctx, &mut app, &label);
        assert_eq!(app.scanner.selected.as_ref().unwrap().pid, child.id());
        let mut scanner = app.scanner;
        scanner.value = "552310085".into();
        scanner.start(true).unwrap();
        finish(&mut scanner, &ctx);
        let hit = scanner.results.as_ref().unwrap().snapshot.clone();
        assert!(hit.hits().iter().any(|h| h.address == address));
        scanner.mode = Mode::Unchanged;
        scanner.start(false).unwrap();
        scanner.job.as_ref().unwrap().progress.cancel();
        finish(&mut scanner, &ctx);
        assert!(Arc::ptr_eq(
            &hit,
            &scanner.results.as_ref().unwrap().snapshot
        ));
        scanner.value = "bad".into();
        assert!(scanner.start(true).is_err());
        assert!(Arc::ptr_eq(
            &hit,
            &scanner.results.as_ref().unwrap().snapshot
        ));
        scanner.start(false).unwrap();
        finish(&mut scanner, &ctx);
        assert!(Arc::ptr_eq(
            &hit,
            &scanner.history.front().unwrap().snapshot
        ));
        scanner.unknown = true;
        render(&mut scanner, &ctx);
        assert!(scanner.estimate.is_some());
        scanner.start(true).unwrap();
        finish(&mut scanner, &ctx);
        assert!(!scanner.unknown && scanner.mode == Mode::Changed);
        scanner.mode = Mode::Exact;
        scanner.value = "552310085".into();
        scanner.start(false).unwrap();
        finish(&mut scanner, &ctx);
        assert!(
            scanner
                .results
                .as_ref()
                .unwrap()
                .snapshot
                .hits()
                .iter()
                .any(|h| h.address == address)
        );
        let row = scanner
            .results
            .as_ref()
            .unwrap()
            .snapshot
            .hits()
            .iter()
            .position(|h| h.address == address)
            .unwrap();
        scanner.selection.rows.insert(row);

        let mut app = crate::App {
            scanner,
            ..Default::default()
        };
        crate::style(&ctx);
        crate::tests::frame(&ctx, &mut app, vec![]);
        crate::tests::click(&ctx, &mut app, "Add selected (1)");
        crate::tests::frame(&ctx, &mut app, vec![]);
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(
            doc.table.entries[0].direct_address().unwrap().location,
            address
        );
        assert_eq!(doc.watches.value(0), Some("552310085"));
        assert!(!doc.table.to_xml().unwrap().contains("<Value>"));
        let hex = format!("{address:X}");
        crate::tests::click(&ctx, &mut app, &hex);
        crate::tests::click(&ctx, &mut app, &hex);
        assert!(!app.scanner.hidden);
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.table.entries.len(), 2);
        assert_eq!(
            doc.table.entries[1].direct_address().unwrap().location,
            address
        );
        check_memory_viewer(&ctx, &mut app, address);
        let doc = app.doc.as_mut().unwrap();
        doc.selected = Some(0);
        doc.organization.extra.insert(1);
        doc.execute_command(crate::organize::Command::Arrange(
            cheat_star::Arrange::Group,
        ))
        .unwrap();
        assert!(!doc.watches.contains(0));
        assert_eq!(doc.watches.value(1), Some("552310085"));
        doc.execute_command(crate::organize::Command::Undo).unwrap();
        assert_eq!(doc.watches.value(0), Some("552310085"));
        assert!(!doc.watches.contains(3));
        check_bound_symbol(&ctx, &mut app, slot, address);
        app.scanner.select(None);
        let out = crate::tests::frame(&ctx, &mut app, vec![]);
        assert!(crate::tests::label(&out, "Memory viewer").is_none());
        assert!(app.doc.as_ref().unwrap().watches.value(0).is_none());
        let scanner = app.scanner;

        assert!(scanner.history.is_empty() && scanner.results.is_none());
        writeln!(child.stdin.take().unwrap(), "done").unwrap();
        assert!(child.wait().unwrap().success());
    }

    fn check_memory_viewer(ctx: &egui::Context, app: &mut crate::App, address: u64) {
        use crate::tests::{click, click_with, frame, label};
        click_with(
            ctx,
            app,
            &format!("{address:X}"),
            egui::PointerButton::Secondary,
        );
        frame(ctx, app, vec![]);
        click(ctx, app, "Browse memory");
        frame(ctx, app, vec![]);
        let out = frame(ctx, app, vec![]);
        for text in [
            "Memory viewer",
            "ASCII",
            "Next page",
            "Auto · 1 s",
            "Add to table",
        ] {
            assert!(label(&out, text).is_some(), "missing {text}");
        }
        click(ctx, app, "95");
        let out = frame(ctx, app, vec![]);
        assert!(label(&out, &format!("{:016X}", address + 1)).is_some());
        click(ctx, app, "E");
        let out = frame(ctx, app, vec![]);
        assert!(label(&out, &format!("{address:016X}")).is_some());
        click(ctx, app, "Next page");
        let out = frame(ctx, app, vec![]);
        let next = address + cheat_star::scan::memory::VIEW_BYTES as u64;
        assert!(label(&out, &format!("{next:016X}")).is_some());
        click(ctx, app, "Previous page");
        click(ctx, app, "Add to table");
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.table.entries.len(), 3);
        assert_eq!(
            doc.table.entries[2].direct_address().unwrap().location,
            address
        );
        assert!(!doc.table.to_xml().unwrap().contains("552310085"));
    }

    fn check_bound_symbol(ctx: &egui::Context, app: &mut crate::App, slot: String, address: u64) {
        use crate::tests::{click, frame};
        let source = "<CheatTable><CheatEntries><CheatEntry><VariableType>4 Bytes</VariableType><Address>[scoreSlot]</Address></CheatEntry></CheatEntries></CheatTable>";
        let table = cheat_star::Table::parse(source.into()).unwrap();
        app.doc = Some(crate::Editor::new(table, None));
        app.scanner.hidden = true;
        frame(ctx, app, vec![]);
        click(ctx, app, "Watch value");
        frame(ctx, app, vec![]);
        assert_eq!(
            app.doc.as_ref().unwrap().watches.status_text(0),
            Some("Unavailable")
        );
        click(ctx, app, "Compatibility");
        frame(ctx, app, vec![]);
        click(ctx, app, "Symbols (1)");
        frame(ctx, app, vec![]);
        click(ctx, app, "scoreslot");
        frame(ctx, app, vec![]);
        click(ctx, app, "Hex base address");
        frame(ctx, app, vec![egui::Event::Text(slot.clone())]);
        click(ctx, app, "Bind");
        frame(ctx, app, vec![]);
        let doc = app.doc.as_ref().unwrap();
        let result = doc.watches.reading(0).unwrap();
        assert_eq!(result.location, address);
        assert_eq!(result.value, "552310085");
        assert_eq!(doc.table.to_xml().unwrap(), source);
        click(ctx, app, "Unbind");
        frame(ctx, app, vec![]);
        click(ctx, app, "Close");
        frame(ctx, app, vec![]);
        assert_eq!(
            app.doc.as_ref().unwrap().watches.status_text(0),
            Some("Unavailable")
        );
        click(ctx, app, "Hex base address");
        frame(ctx, app, vec![egui::Event::Text(slot)]);
        click(ctx, app, "Bind");
        frame(ctx, app, vec![]);
        click(ctx, app, "Browse memory");
        frame(ctx, app, vec![]);
        let out = frame(ctx, app, vec![]);
        assert!(crate::tests::label(&out, "Memory viewer").is_some());
        assert!(crate::tests::label(&out, &format!("{address:016X}")).is_some());
    }
}
