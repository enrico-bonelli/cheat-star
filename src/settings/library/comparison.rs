//! Compare two saved files without replacing the editor or changing the library.
use super::Row;
use crate::desktop::{ACCENT, MUTED, SURFACE, TEXT, filename, i18n::tr};
use cheat_star::compare::{Change, Comparison, Kind};
use eframe::egui::{
    self, Align, Button, Color32, Label, Layout, RichText, ScrollArea, Ui, UiBuilder, vec2,
};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::Duration,
};

const OLD: Color32 = Color32::from_rgb(255, 154, 149);
const WARN: Color32 = Color32::from_rgb(251, 201, 107);

enum Stage {
    Pick,
    Waiting(Receiver<Result<Comparison, String>>),
    Ready(Comparison),
    Failed(String),
}

pub(super) struct View {
    a: PathBuf,
    b: Option<PathBuf>,
    stage: Stage,
    query: String,
    filter: Option<Kind>,
    selected: Option<usize>,
    focus: bool,
}

fn badge(kind: Kind) -> (&'static str, Color32) {
    let (label, color) = match kind {
        Kind::Added => ("Added", ACCENT),
        Kind::Removed => ("Removed", OLD),
        Kind::Modified => ("Modified", Color32::LIGHT_BLUE),
        Kind::Review => ("Review", WARN),
        Kind::Table => ("Table data", TEXT),
    };
    (tr(label), color)
}

fn title(change: &Change) -> &str {
    if change.kind == Kind::Table {
        tr("Table data")
    } else {
        &change.title
    }
}

fn search(ui: &mut Ui, query: &mut String, focus: &mut bool, hint: &str) -> bool {
    let response = ui.add(
        egui::TextEdit::singleline(query)
            .hint_text(tr(hint))
            .desired_width(f32::INFINITY),
    );
    if std::mem::take(focus)
        || ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F))
    {
        crate::desktop::focus_text(&response, query);
    }
    response.changed()
}

fn file_label(ui: &mut Ui, side: &str, path: &Path, color: Color32) {
    ui.horizontal(|ui| {
        ui.colored_label(color, RichText::new(side).strong());
        ui.add(Label::new(filename(path)).truncate())
            .on_hover_text(path.display().to_string());
    });
}

impl View {
    pub(super) fn new(a: PathBuf) -> Self {
        Self {
            a,
            b: None,
            stage: Stage::Pick,
            query: String::new(),
            filter: None,
            selected: None,
            focus: true,
        }
    }

    fn compare(&mut self, second: PathBuf) {
        self.query.clear();
        self.focus = true;
        self.filter = None;
        self.selected = None;
        self.b = Some(second.clone());
        if self.a == second {
            self.stage = Stage::Failed(tr("Choose a different file.").into());
            return;
        }
        let first = self.a.clone();
        let (tx, rx) = mpsc::channel();
        self.stage = match thread::Builder::new()
            .name("table-comparison".into())
            .spawn(move || {
                let report = Comparison::open(&first, &second).map_err(|e| format!("{e:#}"));
                let _ = tx.send(report);
            }) {
            Ok(_) => Stage::Waiting(rx),
            Err(e) => Stage::Failed(e.to_string()),
        };
    }

    fn poll(&mut self, ui: &Ui) {
        if let Stage::Waiting(rx) = &self.stage {
            self.stage = match rx.try_recv() {
                Ok(Ok(report)) => Stage::Ready(report),
                Ok(Err(message)) => Stage::Failed(message),
                Err(TryRecvError::Disconnected) => {
                    Stage::Failed(tr("Analysis interrupted.").into())
                }
                Err(TryRecvError::Empty) => {
                    ui.ctx().request_repaint_after(Duration::from_millis(40));
                    return;
                }
            };
        }
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, rows: &[Row]) -> bool {
        self.poll(ui);
        let size = ui.ctx().content_rect().size();
        let width = (size.x - 64.).clamp(668., 980.);
        let height = (size.y - 228.).clamp(238., 490.);
        ui.set_width(width);
        let mut back = false;
        let mut swap = false;
        ui.horizontal(|ui| {
            ui.heading(tr("Compare tables"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                back = ui.button(tr("Back to library")).clicked();
                if self.b.is_some() {
                    if ui.button(tr("Select another")).clicked() {
                        *self = Self::new(self.a.clone());
                    }
                    swap = ui
                        .add_enabled(
                            matches!(self.stage, Stage::Ready(_)),
                            Button::new(tr("Swap")),
                        )
                        .clicked();
                }
            });
        });
        if back {
            return true;
        }
        if swap && let Some(b) = self.b.take() {
            let previous = std::mem::replace(&mut self.a, b);
            self.compare(previous);
        }
        ui.separator();
        if let Some(b) = &self.b {
            ui.columns(2, |columns| {
                file_label(&mut columns[0], "A", &self.a, OLD);
                file_label(&mut columns[1], "B", b, ACCENT);
            });
        }
        match &self.stage {
            Stage::Pick => self.pick(ui, rows, height),
            Stage::Waiting(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr("Comparing…"));
                });
                ui.add_space(height);
            }
            Stage::Failed(err) => {
                ui.colored_label(OLD, crate::desktop::i18n::diagnostic(err));
                ui.add_space(height);
            }
            Stage::Ready(report) => {
                let mut reset = search(ui, &mut self.query, &mut self.focus, "Search changes");
                ui.horizontal(|ui| {
                    reset |= ui
                        .selectable_value(&mut self.filter, None, tr("All changes"))
                        .changed();
                    for kind in [
                        Kind::Added,
                        Kind::Removed,
                        Kind::Modified,
                        Kind::Review,
                        Kind::Table,
                    ] {
                        let count = report.changes.iter().filter(|c| c.kind == kind).count();
                        if count == 0 {
                            continue;
                        }
                        let (name, color) = badge(kind);
                        reset |= ui
                            .selectable_value(
                                &mut self.filter,
                                Some(kind),
                                RichText::new(format!("{name} {count}")).color(color),
                            )
                            .changed();
                    }
                });
                let q = self.query.trim().to_lowercase();
                let shown: Vec<_> = report
                    .changes
                    .iter()
                    .enumerate()
                    .filter_map(|(i, c)| {
                        let allowed = self.filter.is_none_or(|k| k == c.kind);
                        (allowed && matches_query(c, &q)).then_some(i)
                    })
                    .collect();
                if reset || self.selected.is_none_or(|i| !shown.contains(&i)) {
                    self.selected = shown.first().copied();
                }
                let (body, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
                let (mut left, mut right) = body.split_left_right_at_x(body.left() + width * 0.41);
                left.max.x -= 5.;
                right.min.x += 5.;
                let panel = |ui: &mut Ui, rect: egui::Rect| {
                    ui.painter().rect_filled(rect, 7., SURFACE);
                    let mut child = ui.new_child(UiBuilder::new().max_rect(rect.shrink(10.)));
                    child.set_clip_rect(rect.intersect(ui.clip_rect()));
                    child
                };
                let mut list = panel(ui, left);
                let mut details = panel(ui, right);
                let mut scroll = ScrollArea::vertical().id_salt("comparison-rows");
                if reset {
                    scroll = scroll.vertical_scroll_offset(0.);
                }
                scroll.show_rows(&mut list, 30., shown.len(), |ui, range| {
                    for &i in &shown[range] {
                        let c = &report.changes[i];
                        let (_, color) = badge(c.kind);
                        let mark = match c.kind {
                            Kind::Added => "+",
                            Kind::Removed => "-",
                            Kind::Modified => "~",
                            Kind::Review => "?",
                            Kind::Table => "CT",
                        };
                        let label = format!("{mark}  {}", title(c));
                        let button = Button::selectable(
                            self.selected == Some(i),
                            RichText::new(&label).color(color),
                        )
                        .right_text("")
                        .truncate();
                        if ui
                            .add_sized([ui.available_width(), 30.], button)
                            .on_hover_text(label)
                            .clicked()
                        {
                            self.selected = Some(i);
                        }
                    }
                });
                if let Some(i) = self.selected {
                    ScrollArea::vertical()
                        .id_salt(("comparison-detail", i))
                        .show(&mut details, |ui| {
                            detail(ui, &report.changes[i]);
                        });
                } else {
                    details.weak(if report.changes.is_empty() {
                        tr("No changes detected.")
                    } else {
                        tr("No matching changes.")
                    });
                }
                ui.horizontal(|ui| {
                    ui.label(localized_format!(
                        "{} unchanged",
                        "{} invariate",
                        report.unchanged
                    ));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.colored_label(
                            MUTED,
                            tr("Saved files only. Long values show an excerpt."),
                        );
                    });
                });
            }
        }
        false
    }

    fn pick(&mut self, ui: &mut Ui, rows: &[Row], height: f32) {
        file_label(ui, "A", &self.a, OLD);
        let mut selected = None;
        ui.horizontal(|ui| {
            ui.strong(tr("Choose the second table"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(tr("Browse…")).clicked() {
                    selected = crate::desktop::picker().pick_file();
                }
            });
        });
        let reset = search(
            ui,
            &mut self.query,
            &mut self.focus,
            "File, folder, project, entry or address",
        );
        let q = self.query.trim().to_lowercase();
        let shown: Vec<_> = rows
            .iter()
            .filter(|r| r.path != self.a && r.matches(&q))
            .collect();
        let mut scroll = ScrollArea::vertical()
            .id_salt("choose-comparison")
            .max_height(height)
            .auto_shrink([false, false]);
        if reset {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show_rows(ui, 32., shown.len(), |ui, range| {
            if shown.is_empty() {
                ui.weak(if q.is_empty() {
                    tr("No other tables. Choose a file from disk.")
                } else {
                    tr("No matching tables.")
                });
            }
            for row in &shown[range] {
                let folder = row
                    .path
                    .parent()
                    .unwrap_or(Path::new(""))
                    .display()
                    .to_string();
                let button = Button::new(filename(&row.path))
                    .right_text(RichText::new(folder).size(12.).color(MUTED))
                    .truncate()
                    .min_size(vec2(ui.available_width(), 32.));
                if ui
                    .add_enabled(!matches!(row.summary, Some(Err(_))), button)
                    .on_hover_text(row.path.display().to_string())
                    .clicked()
                {
                    selected = Some(row.path.clone());
                }
            }
        });
        ui.weak(tr("Saved files only. Long values show an excerpt."));
        if let Some(b) = selected {
            self.compare(b);
            ui.ctx().request_repaint();
        }
    }
}

fn matches_query(change: &Change, q: &str) -> bool {
    q.is_empty()
        || title(change).to_lowercase().contains(q)
        || change.fields.iter().any(|f| {
            tr(f.field).to_lowercase().contains(q)
                || f.before
                    .iter()
                    .chain(&f.after)
                    .any(|s| s.to_lowercase().contains(q))
        })
}

fn detail(ui: &mut Ui, change: &Change) {
    ui.strong(title(change));
    if change.kind == Kind::Review {
        ui.colored_label(WARN, tr("Ambiguous match. Entries are shown separately."));
    }
    if change.matched_by_name {
        ui.weak(tr("Matched by name in the same group"));
    }
    for f in &change.fields {
        ui.separator();
        ui.strong(tr(f.field));
        for (side, value, color) in [("A", &f.before, OLD), ("B", &f.after, ACCENT)] {
            if let Some(value) = value {
                ui.horizontal_top(|ui| {
                    ui.colored_label(color, RichText::new(side).strong());
                    ui.add(Label::new(RichText::new(value).monospace().color(color)).wrap());
                });
            }
        }
    }
}
