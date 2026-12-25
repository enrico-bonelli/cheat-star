use crate::desktop::i18n::tr;
#[macro_use]
mod i18n;
mod capabilities;
#[cfg(feature = "dom6")]
mod live;
#[cfg(not(feature = "dom6"))]
#[path = "no_profile.rs"]
mod live;
mod memory;
mod organize;
mod report;
mod sampling;
mod scanner;
mod settings;
mod value_editor;
mod watch;
mod workspace;
use live::Live;
use std::path::{Path, PathBuf};

#[cfg(test)]
use cheat_star::Record;
use cheat_star::{Field, Table, TableRecord, scan::Kind};
use eframe::egui::{
    self, Align, Align2, Button, Color32, Context, FontId, Frame, Key, Layout, Modifiers, Panel,
    RichText, ScrollArea, Sense, TextEdit, Ui, ViewportCommand, vec2,
};

const EXAMPLE: &str = include_str!("../examples/tour.CT");
const ACCENT: Color32 = Color32::from_rgb(93, 224, 192);
const AMBER: Color32 = Color32::from_rgb(255, 190, 94);
const MUTED: Color32 = Color32::from_rgb(152, 167, 187);
const SURFACE: Color32 = Color32::from_rgb(26, 33, 45);
const INK: Color32 = Color32::from_rgb(17, 23, 33);
const TEXT: Color32 = Color32::from_rgb(229, 236, 245);

use crate::cli;
pub(super) fn run() -> eframe::Result {
    let cli::Action::Open(path) = cli::dispatch() else {
        return Ok(());
    };
    let settings = settings::Settings::load();
    let options = eframe::NativeOptions {
        viewport: settings.viewport().with_app_id("cheat-star").with_icon(
            eframe::icon_data::from_png_bytes(include_bytes!("../packaging/cheat-star.png"))
                .expect("bundled application icon"),
        ),
        ..Default::default()
    };
    eframe::run_native(
        "Cheat Star",
        options,
        Box::new(move |cc| {
            style(&cc.egui_ctx);
            let mut app = App::from_settings(settings);
            if let Some(path) = path {
                i18n::with_language(app.settings.language(), || app.open(path));
            }
            Ok(Box::new(app))
        }),
    )
}

fn style(ctx: &Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.global_style_mut(|s| {
        s.spacing.button_padding = vec2(9., 5.);
        s.spacing.interact_size.y = 26.;
        s.spacing.item_spacing = vec2(8., 7.);
        s.visuals.panel_fill = INK;
        s.visuals.extreme_bg_color = Color32::from_rgb(11, 17, 25);
        s.visuals.selection.bg_fill = Color32::from_rgb(37, 85, 87);
        s.visuals.widgets.inactive.bg_fill = Color32::from_rgb(45, 57, 75);
        s.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(45, 57, 75);
        s.visuals.widgets.noninteractive.fg_stroke.color = TEXT;
    });
}

fn focus_text(response: &egui::Response, value: &str) {
    response.request_focus();
    let mut state = TextEdit::load_state(&response.ctx, response.id).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::default(),
            egui::text::CCursor::new(value.chars().count()),
        )));
    state.store(&response.ctx, response.id);
}

fn primary(ui: &mut Ui, title: &str) -> egui::Response {
    ui.add(Button::new(RichText::new(title).color(INK).strong()).fill(ACCENT))
}

fn kind_picker(ui: &mut Ui, id: &str, kind: &mut Kind, width: f32) {
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .height(232.)
        .selected_text(tr(kind.name()))
        .show_ui(ui, |ui| {
            // Keep integers on the left and all other types on the right.
            let (integers, other) = Kind::ALL.split_at(8);
            ui.spacing_mut().interact_size.y = 22.;
            ui.spacing_mut().button_padding.y = 3.;
            egui::Grid::new("types")
                .spacing(vec2(12., 2.))
                .show(ui, |ui| {
                    for (i, &integer) in integers.iter().enumerate() {
                        ui.selectable_value(kind, integer, tr(integer.name()));
                        if let Some(&k) = other.get(i) {
                            ui.selectable_value(kind, k, tr(k.name()));
                        }
                        ui.end_row();
                    }
                });
        });
}

fn panel() -> Frame {
    Frame::new().fill(SURFACE).inner_margin(9)
}

fn picker() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("Cheat Engine XML", &["CT", "ct", "xml"])
}

fn filename(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

enum Pending {
    Open(PathBuf),
    Project(settings::projects::Change),
    New,
    Close,
}

#[derive(Default)]
struct App {
    settings: settings::Settings,
    home: Option<settings::projects::Home>,
    library: Option<settings::library::Dialog>,
    project_dialog: Option<settings::projects::Dialog>,
    workspace: workspace::Workspace,
    live: Live,
    scanner: scanner::Scanner,
    doc: Option<Editor>,
    pending: Option<Pending>,
    draft: Option<watch::Draft>,
    error: Option<String>,
    closing: bool,
    #[cfg(test)]
    file_choices: std::collections::VecDeque<PathBuf>,
}

impl App {
    fn transfer(&mut self, records: Vec<impl Into<TableRecord>>) -> bool {
        let doc = self
            .doc
            .get_or_insert_with(|| Editor::new(Table::empty(), None));
        doc.watches.bind(self.scanner.session.as_ref());
        doc.scripts.bind(self.scanner.session.as_ref());
        if records.is_empty() {
            return true;
        }
        self.error = doc.append(records).err().map(|err| i18n::engine(&err));
        self.error.is_none()
    }

    fn open(&mut self, path: PathBuf) {
        self.open_in(path, None);
    }

    fn open_in(&mut self, path: PathBuf, project: Option<usize>) {
        match Table::open(&path) {
            Ok(table) => {
                // A missing or malformed link must not activate or reorder a project.
                if let Some(i) = project {
                    self.change_project(settings::projects::Change::Switch(i));
                }
                self.home = None;
                self.settings.remember(&path);
                self.doc = Some(Editor::new(table, Some(path)));

                self.error = None;
            }
            Err(err) => {
                self.error = Some(format!(
                    "{} — {}",
                    filename(&path),
                    i18n::diagnostic(&format!("{err:#}"))
                ))
            }
        }
    }

    fn request(&mut self, action: Pending, ctx: &Context) {
        if self.doc.as_ref().is_some_and(|d| d.table.changed()) {
            self.pending = Some(action);
        } else {
            self.execute(action, ctx);
        }
    }

    fn execute(&mut self, action: Pending, ctx: &Context) {
        match action {
            Pending::Open(path) => self.open(path),
            Pending::Project(change) => self.change_project(change),
            Pending::New => {
                self.home = None;
                self.doc = Some(Editor::new(Table::empty(), None));

                self.error = None;
            }
            Pending::Close => {
                self.closing = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn example(&mut self) {
        self.home = None;
        self.doc = Some(Editor::new(
            Table::parse(EXAMPLE.into()).expect("bundled example"),
            None,
        ));
        self.error = None;
    }

    fn pick_open(&mut self) -> Option<PathBuf> {
        #[cfg(test)]
        if let Some(path) = self.file_choices.pop_front() {
            return Some(path);
        }
        picker().pick_file()
    }

    fn save(&mut self) {
        #[cfg(test)]
        if let Some(path) = self.file_choices.pop_front() {
            self.save_to(path);
            return;
        }
        let Some(doc) = self.doc.as_mut() else { return };
        let stem = doc
            .path
            .as_deref()
            .and_then(Path::file_stem)
            .unwrap_or_else(|| std::ffi::OsStr::new("table"))
            .to_string_lossy();
        let mut dialog = picker().set_file_name(format!("{stem}-edited.CT"));
        if let Some(dir) = doc.path.as_deref().and_then(Path::parent) {
            dialog = dialog.set_directory(dir);
        }
        let Some(mut path) = dialog.save_file() else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("CT");
        }
        self.save_to(path);
    }

    fn save_to(&mut self, path: PathBuf) {
        let Some(doc) = self.doc.as_mut() else {
            return;
        };
        match doc.table.save_copy(&path) {
            Ok(table) => {
                let old_keys: Vec<_> = doc
                    .table
                    .entries
                    .iter()
                    .map(cheat_star::Entry::key)
                    .collect();
                self.settings.remember(&path);
                doc.path = Some(path);
                doc.table = table;
                doc.organization = Default::default();
                doc.watches.rekey(&old_keys, &doc.table);
                doc.scripts.rekey(&old_keys, &doc.table);
                self.error = None;
            }
            Err(err) => {
                self.error = Some(localized_format!(
                    "Could not save copy — {err:#}",
                    "Salvataggio della copia non riuscito — {err:#}"
                ))
            }
        }
    }

    fn draw(&mut self, ui: &mut Ui) {
        i18n::with_language(self.settings.language(), || self.draw_localized(ui));
    }

    fn collect_watchpoint_error(&mut self, ctx: &Context) {
        if let Some(err) = self.scanner.watchpoint.take_closed_error() {
            match &mut self.error {
                Some(existing) => {
                    existing.push_str(" · ");
                    existing.push_str(&err);
                }
                None => self.error = Some(err),
            }
            ctx.request_repaint();
        }
    }

    fn draw_localized(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.scanner.watchpoint.poll_state(&ctx);
        self.collect_watchpoint_error(&ctx);
        if !self.closing
            && ctx.input(|i| i.viewport().close_requested())
            && self.doc.as_ref().is_some_and(|d| d.table.changed())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.pending = Some(Pending::Close);
        }
        let active = !self.scanner.range_open()
            && !self.scanner.pointers_open()
            && !self.settings.open
            && self.project_dialog.is_none()
            && self.library.is_none()
            && self.pending.is_none()
            && self.draft.is_none()
            && self.doc.as_ref().is_none_or(|doc| {
                doc.dialog.is_none() && doc.report.is_none() && !doc.scripts.modal_open()
            });
        if active && self.home.is_none() && self.scanner.busy() {
            self.scanner.shortcuts(&ctx);
        }
        let shortcut = |k| active && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, k));
        self.settings.open |= shortcut(Key::Comma);
        if shortcut(Key::B) {
            self.open_library();
        } else if shortcut(Key::P) {
            self.project_dialog = Some(Default::default());
        }
        let mut recent = None;
        let mut open = shortcut(Key::O);
        let mut new_doc = shortcut(Key::N);
        let mut save = shortcut(Key::S);
        let find = shortcut(Key::F);
        if shortcut(Key::L) {
            self.home = None;
            self.scanner.focus_value();
        }
        let mut report = shortcut(Key::I);
        if shortcut(Key::M) && self.scanner.session.is_some() {
            self.scanner.browse_result();
        }
        if self.home.is_none() {
            Panel::top("files")
                .resizable(false)
                .frame(panel())
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("★").size(23.).color(ACCENT));
                        if ui.available_width() > 780. {
                            ui.label(RichText::new("Cheat Star").strong().size(19.).color(TEXT));
                        }
                        if ui
                            .button("⚙")
                            .on_hover_text(tr("Preferences · Ctrl+,"))
                            .clicked()
                        {
                            self.settings.open = true;
                        }
                        if ui.button(tr("Library")).on_hover_text("Ctrl+B").clicked() {
                            self.open_library();
                        }
                        let name = self.settings.project_name();
                        let width = if ui.available_width() > 840. {
                            130.
                        } else {
                            82.
                        };
                        let projects = egui::Button::selectable(
                            name.is_some(),
                            name.unwrap_or(tr("Projects")),
                        )
                        .truncate();
                        if ui
                            .add_sized([width, 26.], projects)
                            .on_hover_text(format!(
                                "{} · Ctrl+P",
                                name.unwrap_or(tr("Game projects"))
                            ))
                            .clicked()
                        {
                            self.project_dialog = Some(Default::default());
                        }
                        recent = self.settings.recent_menu(ui);
                        ui.separator();
                        if let Some(doc) = &self.doc {
                            let mut name = doc
                                .path
                                .as_deref()
                                .map(filename)
                                .unwrap_or_else(|| tr("Untitled.CT").into());
                            if doc.table.changed() {
                                name.push_str("  •");
                            }
                            ui.add_sized(
                                [(ui.available_width() - 462.).max(42.), 28.],
                                egui::Label::new(name).truncate(),
                            )
                            .on_hover_text(
                                doc.path.as_deref().map_or_else(
                                    || tr("Not yet saved").into(),
                                    |p| p.display().to_string(),
                                ),
                            );
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if self.doc.is_some() {
                                save |= primary(ui, tr("Save a copy"))
                                    .on_hover_text("Ctrl+S")
                                    .clicked();
                            }
                            open |= ui
                                .button(tr("Open table"))
                                .on_hover_text("Ctrl+O")
                                .clicked();
                            new_doc |= ui
                                .button(tr("New"))
                                .on_hover_text(tr("New table · Ctrl+N"))
                                .clicked();
                            #[cfg(feature = "dom6")]
                            if ui
                                .selectable_label(self.live.open, "Dominions 6")
                                .on_hover_text(tr("Toggle the read-only resource monitor"))
                                .clicked()
                            {
                                self.live.toggle();
                            }
                            if ui
                                .selectable_label(!self.scanner.hidden, "Scanner")
                                .on_hover_text(tr("Show or hide the scanner"))
                                .clicked()
                            {
                                self.scanner.hidden = !self.scanner.hidden;
                            }
                        });
                    });
                });

            self.live.draw(ui);
        }
        if let Some(doc) = &mut self.doc {
            doc.watches.bind(self.scanner.session.as_ref());
            doc.scripts.bind(self.scanner.session.as_ref());
            Panel::bottom("status")
                .frame(Frame::new().fill(SURFACE).inner_margin(5))
                .resizable(false)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(localized_format!(
                            "CT v{}   ·   {} entries",
                            "CT v{}   ·   {} voci",
                            doc.table.version,
                            doc.table.entries.len()
                        ));
                        report |= ui
                            .small_button(tr("Compatibility"))
                            .on_hover_text(tr("Check entries and symbols · Ctrl+I"))
                            .clicked();
                        if doc.table.changed() {
                            ui.colored_label(ACCENT, tr("Unsaved"));
                        }
                        if !doc.organization.extra.is_empty() {
                            ui.colored_label(
                                ACCENT,
                                localized_format!(
                                    "{} selected",
                                    "{} selezionate",
                                    doc.organization.extra.len() + 1
                                ),
                            );
                        }
                        doc.watches.status(ui);
                        doc.scripts.status(ui);
                    });
                });
        }
        if active {
            let dropped = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned()));
            if let Some(path) = recent
                .or(dropped)
                .or_else(|| open.then(|| self.pick_open()).flatten())
            {
                self.request(Pending::Open(path), &ctx);
            } else if new_doc {
                self.request(Pending::New, &ctx);
            } else if save {
                self.save();
            }
        }

        if let Some(reason) = &self.settings.warning {
            let reason = i18n::diagnostic(reason);
            let mut dismiss = false;
            Panel::bottom("settings-error")
                .resizable(false)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        dismiss = ui.button(tr("Dismiss")).clicked();
                        ui.colored_label(
                            Color32::LIGHT_RED,
                            localized_format!("Preferences · {reason}", "Preferenze · {reason}"),
                        );
                    });
                });
            if dismiss {
                self.settings.warning = None;
            }
        }
        if let Some(message) = self.settings.project_warning() {
            Panel::bottom("project-error")
                .resizable(false)
                .show(ui, |ui| {
                    ui.colored_label(
                        Color32::LIGHT_RED,
                        format!("{} · {message}", tr("Projects not saved")),
                    );
                });
        }
        if let Some(message) = &self.error {
            let mut dismiss = false;
            Panel::bottom("error")
                .resizable(false)
                .frame(panel())
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        dismiss = ui.button(tr("Dismiss")).clicked();
                        ui.colored_label(Color32::LIGHT_RED, message);
                    });
                });
            if dismiss {
                self.error = None;
            }
        }

        if self.home.is_some() {
            self.home_ui(ui, active);
            self.settings_ui(&ctx);
            self.project_ui(&ctx);
            self.library_ui(&ctx);
            return;
        }

        let was_busy = self.scanner.busy();
        self.scanner.poll(ui);
        if active && !was_busy {
            self.scanner.shortcuts(&ctx);
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let mut panes = self.workspace.panes(ui, !self.scanner.hidden);
            if let Some(scan) = &mut panes.scan {
                self.scanner.draw(scan, &self.live);
                if let Some(request) = self.scanner.transfer.take() {
                    use scanner::Transfer;
                    let (records, single) = match request {
                        Transfer::Connect => (Vec::new(), None),
                        Transfer::Batch(records) => (records, None),
                        Transfer::Single(index, record) => (vec![record], Some(index)),
                    };
                    if self.transfer(records) {
                        self.scanner.transferred(single);
                    }
                }
            }
            if let Some(doc) = &mut self.doc {
                doc.watches.bind(self.scanner.session.as_ref());
                doc.scripts.bind(self.scanner.session.as_ref());
                if doc.scripts.poll(&ctx, &doc.table, &mut doc.collapsed) {
                    doc.watches.refresh();
                    self.scanner.visible.invalidate();
                }
                doc.watches.tick(&panes.table.list);
                if active {
                    doc.organization.shortcuts(&ctx);
                }
                doc.draw(
                    &mut panes.table,
                    find,
                    &self.live,
                    active && !self.scanner.viewer.is_open() && !self.scanner.watchpoint.is_open(),
                );
                if let Some(command) = doc.organization.pending.take() {
                    if let Err(err) = doc.execute_command(command) {
                        self.error = Some(i18n::engine(&err));
                    }
                    ctx.request_repaint();
                }
                if let Some((at, kind)) = doc.browse.take() {
                    self.scanner.viewer.browse(at, kind);
                }
                if let Some((at, kind)) = doc.find_pointers.take() {
                    self.scanner.open_pointer_scanner(at, kind);
                }
                if let Some((at, kind, access)) = doc.find_access.take()
                    && let Some(session) = self.scanner.session.as_ref()
                {
                    let size = memory::watch_size_for_kind(at, kind);
                    self.scanner
                        .watchpoint
                        .start(std::sync::Arc::clone(session), at, access, size);
                }
                if std::mem::take(&mut doc.add_requested) {
                    self.draft = Some(watch::Draft::default());
                }
            } else {
                let ui = &mut panes.table.list;
                ui.horizontal(|ui| {
                    ui.heading(tr("Address table"));
                    if ui.button(tr("New group")).clicked() {
                        let mut editor = Editor::new(Table::empty(), None);
                        if let Err(err) = editor.execute_command(organize::Command::NewGroup) {
                            self.error = Some(i18n::engine(&err));
                        } else {
                            self.doc = Some(editor);
                        }
                    }
                    if ui.button(tr("Add address")).clicked() {
                        self.draft = Some(watch::Draft::default());
                    }
                });
                ui.separator();
                ui.add_space((ui.available_height() * 0.22).max(0.));
                ui.vertical_centered(|ui| {
                    ui.colored_label(MUTED, tr("Add scan results or drop a .CT file here."));
                    if ui.button(tr("Explore the example")).clicked() {
                        self.example();
                    }
                });
                let ui = &mut panes.table.tools;
                ui.heading(tr("Inspector"));
                ui.separator();
                ui.colored_label(
                    MUTED,
                    tr("Select a table entry to view its address, type and live value."),
                );
            }
        });
        if !self.settings.open
            && self.project_dialog.is_none()
            && self.library.is_none()
            && self.pending.is_none()
            && self.draft.is_none()
            && self.doc.as_ref().is_none_or(|doc| {
                doc.dialog.is_none() && doc.report.is_none() && !doc.scripts.modal_open()
            })
            && self.scanner.session.is_some()
            && let Some(insn_addr) = self.scanner.watchpoint.draw(&ctx)
        {
            self.scanner.viewer.browse_disasm(insn_addr);
        }
        self.collect_watchpoint_error(&ctx);
        if !self.settings.open
            && self.project_dialog.is_none()
            && self.library.is_none()
            && self.pending.is_none()
            && self.draft.is_none()
            && self.doc.as_ref().is_none_or(|doc| {
                doc.dialog.is_none() && doc.report.is_none() && !doc.scripts.modal_open()
            })
            && let Some(session) = self.scanner.session.as_ref()
            && let Some(record) = self.scanner.viewer.draw(&ctx, session)
        {
            self.transfer(vec![record]);
        }
        if let Some(draft) = self.scanner.viewer.draft.take() {
            self.draft = Some(draft);
        }
        if std::mem::take(&mut self.scanner.viewer.request_writes) {
            self.scanner
                .change_access(&ctx, cheat_star::scan::AccessMode::ReadWrite);
        }
        if std::mem::take(&mut self.scanner.viewer.wrote) {
            self.scanner.visible.invalidate();
            if let Some(doc) = &mut self.doc {
                doc.watches.refresh();
            }
        }
        if self.pending.is_none()
            && let Some(draft) = &mut self.draft
            && let Some(action) = draft.draw(&ctx)
        {
            self.draft = None;
            if let watch::Action::Add(record) = action {
                self.transfer(vec![record]);
            }
        }
        if self.pending.is_none()
            && self.draft.is_none()
            && let Some(doc) = &mut self.doc
        {
            if active && report && doc.dialog.is_none() {
                doc.report = Some(report::Dialog::new(&doc.table));
            }
            doc.draw_dialog(&ctx);
            doc.draw_report(&ctx, &self.live);
            doc.scripts.draw_dialogs(&ctx);
        }
        self.settings_ui(&ctx);
        self.project_ui(&ctx);
        self.library_ui(&ctx);
        if self.pending.is_none()
            && let Some(record) = self.scanner.range_dialog(&ctx)
        {
            self.transfer(vec![record]);
        }
        if self.pending.is_none()
            && let Some(record) = self.scanner.pointer_dialog(&ctx)
        {
            self.transfer(vec![record]);
        }
        if self.pending.is_some() {
            let mut discard = false;
            let mut cancel = false;
            let modal = egui::Modal::new("discard".into()).show(&ctx, |ui| {
                ui.heading(tr("Discard unsaved edits?"));
                ui.label(tr("Cancel to save a copy first."));
                ui.horizontal(|ui| {
                    cancel = primary(ui, tr("Cancel")).clicked();
                    discard = ui.button(tr("Discard edits")).clicked();
                });
            });
            if discard {
                let action = self.pending.take().unwrap();
                self.execute(action, &ctx);
            } else if cancel || modal.should_close() {
                self.pending = None;
            }
        }
    }
}

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.settings.flush();
        if let Some(error) = &self.settings.warning {
            eprintln!("Cheat Star preferences: {error}");
        }
        if let Some(error) = self.settings.project_warning() {
            eprintln!("Cheat Star projects: {error}");
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.draw(ui);
    }
}

struct Editor {
    dialog: Option<value_editor::Dialog>,
    report: Option<report::Dialog>,
    organization: organize::State,
    rename: bool,
    table: Table,
    path: Option<PathBuf>,
    query: String,
    collapsed: Vec<bool>,
    support: Option<capabilities::Inspection>,
    selected: Option<usize>,
    show_lua: bool,
    watches: watch::Watches,
    scripts: scripts::ScriptRunner,
    add_requested: bool,
    browse: Option<(u64, Kind)>,
    find_pointers: Option<(u64, Kind)>,
    find_access: Option<(u64, Kind, cheat_star::scan::WatchAccess)>,
    reveal_added: bool,
}

#[path = "desktop/editor.rs"]
mod editor;
#[path = "desktop/scripts.rs"]
mod scripts;
#[cfg(test)]
#[path = "desktop/tests.rs"]
mod tests;
