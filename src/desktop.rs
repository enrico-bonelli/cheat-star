use crate::desktop::i18n::tr;
#[macro_use]
mod i18n;
#[path = "desktop/agent.rs"]
mod agent;
mod capabilities;
#[path = "desktop/event_loop.rs"]
mod event_loop;
mod hotkeys;
mod memory;
mod organize;
mod report;
mod sampling;
mod scanner;
mod script_editor;
mod settings;
mod value_editor;
mod watch;
mod workspace;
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
    event_loop::run(options, move |ctx| {
        style(ctx);
        let mut app = App::from_settings(settings);
        if let Some(path) = path {
            i18n::with_language(app.settings.language(), || app.open(path));
        }
        app
    })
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
        // Windows, menus and dividers in the blues of the panels.
        let edge = Color32::from_rgb(52, 65, 84);
        s.visuals.window_fill = SURFACE;
        s.visuals.window_stroke = (1., edge).into();
        s.visuals.faint_bg_color = Color32::from_rgb(31, 39, 53);
        s.visuals.widgets.noninteractive.bg_fill = SURFACE;
        s.visuals.widgets.noninteractive.bg_stroke = (1., Color32::from_rgb(42, 52, 68)).into();
        let hot = &mut s.visuals.widgets.hovered;
        hot.bg_fill = Color32::from_rgb(58, 74, 97);
        hot.weak_bg_fill = hot.bg_fill;
        hot.bg_stroke = (1., Color32::from_rgb(86, 109, 138)).into();
        let pressed = &mut s.visuals.widgets.active;
        pressed.bg_fill = Color32::from_rgb(37, 85, 87);
        pressed.weak_bg_fill = pressed.bg_fill;
        pressed.bg_stroke = (1., ACCENT).into();
        let open = &mut s.visuals.widgets.open;
        open.bg_fill = Color32::from_rgb(35, 45, 61);
        open.weak_bg_fill = open.bg_fill;
        open.bg_stroke = (1., edge).into();
        let small = s.text_styles.get_mut(&egui::TextStyle::Small);
        small.expect("built-in text style").size = 11.;
        let widgets = &mut s.visuals.widgets;
        for look in [
            &mut widgets.noninteractive,
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
            &mut widgets.open,
        ] {
            look.corner_radius = 4.into();
        }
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
    /// Open a table inside the project at this index.
    OpenIn(PathBuf, usize),
    Project(settings::projects::Change),
    New,
    Example,
    Close,
    ReadOnly,
    DisallowScripts,
    /// Attach to another process, or disconnect.
    Process(Option<cheat_star::scan::Process>),
}

impl Pending {
    fn closes_table(&self) -> bool {
        !matches!(
            self,
            Self::ReadOnly | Self::DisallowScripts | Self::Process(_)
        )
    }
}

/// What to do with active scripts before a [`Pending`] action.
#[derive(Default)]
enum ActiveScripts {
    #[default]
    Ask,
    /// Run every `[DISABLE]`. Holds the record being turned off.
    Stop(Option<usize>),
    Failed(String),
    Leave,
}

#[derive(Clone)]
enum ConsentAction {
    Scripts { toggle_key: Option<usize> },
    EditScanValue { address: u64, kind: Kind },
    EditTableValue { key: usize },
    FreezeTableValue { key: usize },
    EditMultipleTableValues { keys: Vec<usize> },
    ActivateRows { keys: Vec<usize>, scripts: bool },
}

struct QuickConsent {
    session: std::sync::Weak<cheat_star::scan::Session>,
    process_name: String,
    needs_writes: bool,
    action: ConsentAction,
}

struct PendingAfterWrite {
    process: cheat_star::scan::Process,
    action: ConsentAction,
}

#[derive(Default)]
struct App {
    settings: settings::Settings,
    home: Option<settings::projects::Home>,
    library: Option<settings::library::Dialog>,
    project_dialog: Option<settings::projects::Dialog>,
    workspace: workspace::Workspace,
    scanner: scanner::Scanner,
    hotkeys: hotkeys::Manager,
    agent: agent::Agent,
    doc: Option<Editor>,
    pending: Option<Pending>,
    active_scripts: ActiveScripts,
    consent: Option<QuickConsent>,
    after_write: Option<PendingAfterWrite>,
    draft: Option<watch::Draft>,
    last_draft_kind: Option<(Kind, usize)>,
    template_request: Option<(
        std::sync::Arc<cheat_star::scan::Session>,
        u64,
        cheat_star::compat::InjectionKind,
    )>,
    pending_template: sampling::Pending<cheat_star::compat::InjectionTemplate>,
    error: Option<String>,
    closing: bool,
    #[cfg(test)]
    file_choices: std::collections::VecDeque<PathBuf>,
}

impl App {
    fn new_draft(&self) -> watch::Draft {
        match self.last_draft_kind {
            Some((kind, units)) => watch::Draft::with_kind(kind, units),
            None => watch::Draft::default(),
        }
    }

    fn remember_draft_kind(&mut self, address: &cheat_star::Address) {
        let units = if address.kind.text() {
            address.units()
        } else {
            16
        };
        self.last_draft_kind = Some((address.kind, units));
        self.scanner.viewer.remember_added_kind(address);
    }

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
                self.show_table(table, path);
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

    fn show_table(&mut self, table: Table, path: PathBuf) {
        self.home = None;
        self.settings.remember(&path);
        self.doc = Some(Editor::new(table, Some(path)));
        self.error = None;
    }

    fn request(&mut self, action: Pending, ctx: &Context) {
        if self.must_ask(&action) {
            self.active_scripts = ActiveScripts::Ask;
            self.pending = Some(action);
        } else {
            self.execute(action, ctx);
        }
    }

    fn must_ask(&self, action: &Pending) -> bool {
        self.doc.as_ref().is_some_and(|doc| {
            doc.scripts.engaged() || action.closes_table() && doc.table.changed()
        })
    }

    /// Resolve what still blocks the pending action: first scripts whose
    /// `[DISABLE]` has not run, then unsaved edits.
    fn draw_pending(&mut self, ctx: &Context) {
        let Some(action) = &self.pending else {
            return;
        };
        let engaged = self.doc.as_ref().is_some_and(|d| d.scripts.engaged());
        if engaged && !matches!(self.active_scripts, ActiveScripts::Leave) {
            self.draw_active_scripts(ctx);
            return;
        }
        let unsaved = action.closes_table() && self.doc.as_ref().is_some_and(|d| d.table.changed());
        let mut discard = !unsaved;
        let mut cancel = false;
        if unsaved {
            let modal = egui::Modal::new("discard".into()).show(ctx, |ui| {
                ui.heading(tr("Discard unsaved edits?"));
                ui.label(tr("Cancel to save a copy first."));
                ui.horizontal(|ui| {
                    cancel = primary(ui, tr("Cancel")).clicked();
                    discard = ui.button(tr("Discard edits")).clicked();
                });
            });
            cancel |= modal.should_close();
        }
        if discard {
            let action = self.pending.take().unwrap();
            self.execute(action, ctx);
        } else if cancel {
            self.pending = None;
        }
    }

    fn draw_active_scripts(&mut self, ctx: &Context) {
        let Some(doc) = &mut self.doc else {
            return;
        };
        if let ActiveScripts::Stop(current) = &mut self.active_scripts {
            match doc.scripts.stop_all(ctx, &doc.table, current) {
                scripts::Stopping::Failed(reason) => {
                    self.active_scripts = ActiveScripts::Failed(reason);
                }
                _ => ctx.request_repaint_after(std::time::Duration::from_millis(16)),
            }
        }
        // A [DISABLE] block may show its own dialog.
        if doc.scripts.modal_open() {
            doc.scripts.draw_dialogs(ctx);
            return;
        }
        let stopping = matches!(self.active_scripts, ActiveScripts::Stop(_));
        let (mut cancel, mut stop, mut leave) = (false, false, false);
        let modal = egui::Modal::new("active-scripts".into()).show(ctx, |ui| {
            ui.set_max_width(460.);
            ui.heading(tr("Scripts are still active"));
            if stopping {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr("Running [DISABLE]…"));
                });
                cancel = ui.button(tr("Cancel")).clicked();
                return;
            }
            if let ActiveScripts::Failed(reason) = &self.active_scripts {
                ui.colored_label(egui::Color32::LIGHT_RED, tr("A script could not be disabled."));
                egui::ScrollArea::vertical().max_height(120.).show(ui, |ui| {
                    ui.label(i18n::diagnostic(reason));
                });
            }
            ui.label(tr(
                "Disable them now to undo their changes. Otherwise the game keeps those changes and Cheat Star can no longer undo them.",
            ));
            ui.horizontal(|ui| {
                stop = primary(ui, tr("Disable and continue")).clicked();
                leave = ui.button(tr("Leave active")).clicked();
                cancel = ui.button(tr("Cancel")).clicked();
            });
        });
        if stop {
            self.active_scripts = ActiveScripts::Stop(None);
            ctx.request_repaint();
        } else if leave {
            self.active_scripts = ActiveScripts::Leave;
            ctx.request_repaint();
        } else if cancel || modal.should_close() {
            self.pending = None;
        }
    }

    fn execute(&mut self, action: Pending, ctx: &Context) {
        match action {
            Pending::Open(path) => self.open(path),
            Pending::OpenIn(path, project) => self.open_in(path, Some(project)),
            Pending::Example => self.example(),
            Pending::ReadOnly => {
                self.hotkeys.disable();
                self.agent.only_read();
                self.scanner
                    .change_access(ctx, cheat_star::scan::AccessMode::ReadOnly);
            }
            Pending::DisallowScripts => {
                self.agent.only_read();
                if let Some(doc) = &mut self.doc {
                    doc.scripts.set_allow_scripts(false);
                }
            }
            Pending::Process(process) => {
                self.hotkeys.disable();
                self.scanner.select(process);
            }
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
                doc.rekey_batch(&old_keys);
                doc.rekey_repair(&old_keys);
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

    fn request_injection_template(
        &mut self,
        ctx: &Context,
        session: std::sync::Arc<cheat_star::scan::Session>,
        address: u64,
        kind: cheat_star::compat::InjectionKind,
    ) {
        self.pending_template.invalidate();
        self.template_request = Some((session, address, kind));
        ctx.request_repaint();
    }

    fn poll_injection_template(&mut self, ctx: &Context) {
        let Some((session, address, kind)) = self.template_request.clone() else {
            return;
        };
        // The address means nothing in another process.
        if self
            .scanner
            .session
            .as_ref()
            .is_none_or(|now| now.process() != session.process())
        {
            self.template_request = None;
            self.pending_template.invalidate();
            return;
        }
        // Never replace a script that is still being edited.
        if self
            .doc
            .as_ref()
            .is_some_and(|doc| doc.script_dialog.is_some())
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
            return;
        }
        let opts = cheat_star::compat::InjectionTemplateOptions {
            kind,
            ..Default::default()
        };
        if let Some(res) = self.pending_template.poll(ctx, || {
            move || {
                cheat_star::compat::generate_injection_template_session(&session, address, &opts)
            }
        }) {
            self.template_request = None;
            match res {
                Ok(tpl) => {
                    let doc = self
                        .doc
                        .get_or_insert_with(|| Editor::new(Table::empty(), None));
                    doc.watches.bind(self.scanner.session.as_ref());
                    doc.scripts.bind(self.scanner.session.as_ref());
                    doc.open_new_script_with(tpl.description, tpl.script);
                    ctx.request_repaint();
                }
                Err(err) => {
                    self.error = Some(i18n::engine(&err));
                    ctx.request_repaint();
                }
            }
        }
    }

    /// Searching a large module for a unique signature can take seconds.
    fn draw_template_wait(&mut self, ctx: &Context) {
        if self.template_request.is_none()
            || self
                .doc
                .as_ref()
                .is_some_and(|doc| doc.script_dialog.is_some())
        {
            return;
        }
        let mut cancel = false;
        egui::Window::new("template-wait")
            .title_bar(false)
            .resizable(false)
            .fade_in(false)
            .fade_out(false)
            .anchor(egui::Align2::CENTER_BOTTOM, vec2(0., -12.))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr("Preparing injection template…"));
                    cancel = ui.button(tr("Cancel")).clicked();
                });
            });
        if cancel {
            self.template_request = None;
            self.pending_template.invalidate();
        }
    }

    fn collect_watchpoint_error(&mut self, ctx: &Context) {
        for err in [
            self.scanner.watchpoint.take_closed_error(),
            self.scanner.insn_access.take_closed_error(),
            self.scanner.debugger.take_closed_error(),
        ]
        .into_iter()
        .flatten()
        {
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

    fn request_consent(&mut self, action: ConsentAction) {
        let Some(session) = self.scanner.session.as_ref() else {
            self.scanner.focus_process();
            self.error = Some(tr("Connect a process in Scanner first").into());
            return;
        };
        let proc = session.process();
        self.consent = Some(QuickConsent {
            session: std::sync::Arc::downgrade(session),
            process_name: format!("{} · PID {}", proc.name, proc.pid),
            needs_writes: !session.is_writable(),
            action,
        });
    }

    fn execute_consent_action(&mut self, ctx: &Context, action: ConsentAction) {
        match action {
            ConsentAction::Scripts { toggle_key } => {
                if let Some(doc) = &mut self.doc {
                    doc.watches.bind(self.scanner.session.as_ref());
                    doc.scripts.bind(self.scanner.session.as_ref());
                    doc.scripts.set_allow_scripts(true);
                    if let Some(key) = toggle_key
                        && let Some(idx) = doc.table.entries.iter().position(|e| e.key() == key)
                    {
                        doc.selected = Some(idx);
                        doc.organization.reset_selection();
                        doc.show_lua = false;
                        let _ = doc.scripts.toggle(ctx, &doc.table, idx);
                    }
                    ctx.request_repaint();
                }
            }
            ConsentAction::EditScanValue { address, kind } => {
                self.scanner.viewer.edit(address, kind);
                ctx.request_repaint();
            }
            ConsentAction::EditTableValue { key } => {
                if let Some(doc) = &mut self.doc {
                    doc.watches.bind(self.scanner.session.as_ref());
                    if let Some(idx) = doc.table.entries.iter().position(|e| e.key() == key) {
                        doc.selected = Some(idx);
                        doc.organization.reset_selection();
                        doc.show_lua = false;
                        doc.open_batch_edit(vec![key]);
                        ctx.request_repaint();
                    }
                }
            }
            ConsentAction::FreezeTableValue { key } => {
                if let Some(doc) = &mut self.doc
                    && let Some(session) = self.scanner.session.as_ref()
                {
                    doc.watches.bind(Some(session));
                    if let Some(idx) = doc.table.entries.iter().position(|e| e.key() == key)
                        && let Ok(plan) = doc.table.watch(idx)
                    {
                        doc.selected = Some(idx);
                        doc.organization.reset_selection();
                        doc.show_lua = false;
                        if !doc.watches.contains(idx) {
                            doc.watches.add(idx, plan.clone());
                        }
                        let value = doc
                            .watches
                            .editable(idx)
                            .map(str::to_owned)
                            .or_else(|| doc.watches.sample_editable_now(&plan));
                        if let Some(val) = value {
                            if let Err(err) = doc.watches.freeze(key, plan, val) {
                                self.error = Some(i18n::engine(&err));
                            }
                        } else {
                            self.error = Some(tr("Enter or watch a value first").into());
                        }
                        ctx.request_repaint();
                    }
                }
            }
            ConsentAction::EditMultipleTableValues { keys } => {
                if let Some(doc) = &mut self.doc {
                    doc.watches.bind(self.scanner.session.as_ref());
                    doc.open_batch_edit(keys);
                    ctx.request_repaint();
                }
            }
            ConsentAction::ActivateRows { keys, scripts } => {
                if let Some(doc) = &mut self.doc {
                    doc.watches.bind(self.scanner.session.as_ref());
                    doc.scripts.bind(self.scanner.session.as_ref());
                    if scripts {
                        doc.scripts.set_allow_scripts(true);
                    }
                    doc.switch_rows(keys, true);
                    ctx.request_repaint();
                }
            }
        }
    }

    fn poll_consent_and_after_write(&mut self, ctx: &Context) {
        if let Some(consent) = &self.consent {
            let still_same_session = self.scanner.session.as_ref().is_some_and(|s| {
                consent
                    .session
                    .upgrade()
                    .is_some_and(|c| std::sync::Arc::ptr_eq(s, &c))
            });
            if !still_same_session {
                self.consent = None;
            }
        }
        if !self.scanner.busy()
            && let Some(pending) = self.after_write.take()
            && self
                .scanner
                .session
                .as_ref()
                .is_some_and(|s| s.is_writable() && *s.process() == pending.process)
        {
            self.execute_consent_action(ctx, pending.action);
        }
    }

    fn draw_session_bar(&mut self, ui: &mut Ui, ctx: &Context) {
        let session = self.scanner.session.clone();
        let writable = session.as_ref().is_some_and(|s| s.is_writable());
        let busy = self.scanner.busy();
        let mut request_scripts_consent = false;
        let mut read_only = false;
        let mut disallow_scripts = false;
        Panel::top("session-bar")
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(Color32::from_rgb(20, 28, 39))
                    .inner_margin(egui::Margin::symmetric(9, 3)),
            )
            .show(ui, |ui| {
                ui.spacing_mut().button_padding = vec2(6., 2.);
                ui.spacing_mut().interact_size.y = 20.;
                ui.spacing_mut().item_spacing.x = 6.;
                ui.horizontal(|ui| {
                    let color = match &session {
                        None => MUTED,
                        Some(_) if writable => AMBER,
                        Some(_) => ACCENT,
                    };
                    // The fonts have no filled circle.
                    let (dot, _) = ui.allocate_exact_size(vec2(12., 22.), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 4.5, color);
                    let reserve = match (&session, &self.doc) {
                        (None, _) => 0.,
                        (Some(_), None) => 340.,
                        (Some(_), Some(_)) => 540.,
                    };
                    let room = ui.available_width() - reserve;
                    self.scanner.process_picker(ui, room);
                    let Some(session) = &session else {
                        return;
                    };
                    ui.colored_label(
                        color,
                        if busy {
                            tr("Attaching…")
                        } else if writable {
                            tr("Writable")
                        } else {
                            tr("Read only")
                        },
                    );
                    if busy {
                        ui.spinner();
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .button(tr("Memory browser"))
                            .on_hover_text(tr("Open memory viewer · Ctrl+M"))
                            .clicked()
                        {
                            self.scanner.browse_result();
                        }
                        let mode_btn = if busy {
                            tr("Attaching…")
                        } else if writable {
                            tr("Switch to read-only")
                        } else {
                            tr("Enable writes")
                        };
                        let mode_hint = if writable {
                            tr("Re-attach read-only and stop active freezes")
                        } else {
                            tr("Re-attach with write access to edit or freeze live values")
                        };
                        if ui
                            .add_enabled(!busy, Button::new(mode_btn))
                            .on_hover_text(mode_hint)
                            .clicked()
                        {
                            if writable {
                                read_only = true;
                            } else {
                                self.scanner
                                    .change_access(ctx, cheat_star::scan::AccessMode::ReadWrite);
                            }
                        }
                        if let Some(doc) = &mut self.doc {
                            let hk_count = hotkeys::count_table_hotkeys(&doc.table);
                            let mut hk_on = self.hotkeys.enabled();
                            let hk_label = if hk_count > 0 {
                                format!("{} ({hk_count})", tr("Hotkeys"))
                            } else {
                                tr("Hotkeys").into()
                            };
                            let hk_tip = if !writable {
                                tr("Enable writes to activate table hotkeys").into()
                            } else if hk_on {
                                let backend = self.hotkeys.backend().label();
                                localized_format!(
                                    "Active · {backend} · Add your user to the 'input' group for Wayland global capture",
                                    "Attive · {backend} · Aggiungi l’utente al gruppo 'input' per la cattura globale su Wayland"
                                )
                            } else {
                                tr("Enable global & in-app table hotkeys for this session").into()
                            };
                            if ui
                                .add_enabled(writable, egui::Checkbox::new(&mut hk_on, hk_label))
                                .on_hover_text(&hk_tip)
                                .on_disabled_hover_text(hk_tip)
                                .changed()
                            {
                                self.hotkeys.set_enabled(hk_on, ctx);
                            }
                            doc.scripts.bind(Some(session));
                            let mut allow = doc.scripts.allow_scripts();
                            let enabled = !doc.scripts.busy() || doc.scripts.modal_open();
                            let resp = ui
                                .add_enabled(
                                    enabled,
                                    egui::Checkbox::new(&mut allow, tr("Allow scripts")),
                                )
                                .on_hover_text(if writable {
                                    tr("Allow executing Auto Assembler and Lua scripts on the connected process")
                                } else {
                                    tr("Click to enable writes and allow scripts on the connected process")
                                });
                            if resp.changed() {
                                if writable {
                                    if allow {
                                        doc.scripts.set_allow_scripts(true);
                                    } else {
                                        disallow_scripts = true;
                                    }
                                } else {
                                    request_scripts_consent = true;
                                }
                            }
                        }
                    });
                });
            });
        if read_only {
            self.request(Pending::ReadOnly, ctx);
        }
        if disallow_scripts {
            self.request(Pending::DisallowScripts, ctx);
        }
        if request_scripts_consent {
            self.request_consent(ConsentAction::Scripts { toggle_key: None });
        }
    }

    fn draw_consent_modal(&mut self, ctx: &Context) {
        let Some(consent) = &self.consent else {
            return;
        };
        let (heading, message, confirm_label) = match (&consent.action, consent.needs_writes) {
            (
                ConsentAction::Scripts {
                    toggle_key: Some(_),
                }
                | ConsentAction::ActivateRows { scripts: true, .. },
                true,
            ) => (
                tr("Enable writes and scripts?"),
                localized_format!(
                    "Enable writes and scripts for {}?",
                    "Abilitare scritture e script per {}?",
                    consent.process_name
                ),
                tr("Enable & activate"),
            ),
            (ConsentAction::Scripts { toggle_key: None }, true) => (
                tr("Enable writes and scripts?"),
                localized_format!(
                    "Enable writes and scripts for {}?",
                    "Abilitare scritture e script per {}?",
                    consent.process_name
                ),
                tr("Enable writes & scripts"),
            ),
            (
                ConsentAction::Scripts { .. } | ConsentAction::ActivateRows { scripts: true, .. },
                false,
            ) => (
                tr("Enable scripts?"),
                localized_format!(
                    "Allow running scripts on {}?",
                    "Consentire l’esecuzione di script su {}?",
                    consent.process_name
                ),
                tr("Enable & activate"),
            ),
            (
                ConsentAction::EditScanValue { .. }
                | ConsentAction::EditTableValue { .. }
                | ConsentAction::EditMultipleTableValues { .. },
                _,
            ) => (
                tr("Enable writes?"),
                localized_format!(
                    "Enable writes for {} to edit this value?",
                    "Abilitare le scritture per {} per modificare questo valore?",
                    consent.process_name
                ),
                tr("Enable writes & edit"),
            ),
            (
                ConsentAction::FreezeTableValue { .. }
                | ConsentAction::ActivateRows { scripts: false, .. },
                _,
            ) => (
                tr("Enable writes?"),
                localized_format!(
                    "Enable writes for {} to freeze this value?",
                    "Abilitare le scritture per {} per bloccare questo valore?",
                    consent.process_name
                ),
                tr("Enable writes & freeze"),
            ),
        };
        let mut confirm = false;
        let mut cancel = false;
        let modal = egui::Modal::new("quick-consent".into()).show(ctx, |ui| {
            ui.set_width(380.);
            ui.heading(heading);
            ui.label(message);
            ui.add_space(6.);
            ui.horizontal(|ui| {
                confirm = primary(ui, confirm_label).clicked();
                cancel = ui.button(tr("Cancel")).clicked();
            });
        });
        if confirm {
            let consent = self.consent.take().unwrap();
            if consent.needs_writes {
                if let Some(session) = self.scanner.session.as_ref() {
                    self.after_write = Some(PendingAfterWrite {
                        process: session.process().clone(),
                        action: consent.action,
                    });
                    self.scanner
                        .change_access(ctx, cheat_star::scan::AccessMode::ReadWrite);
                }
            } else {
                self.execute_consent_action(ctx, consent.action);
            }
        } else if cancel || modal.should_close() {
            self.consent = None;
        }
    }

    fn draw_localized(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.scanner.poll_watchers(&ctx);
        self.collect_watchpoint_error(&ctx);
        self.poll_injection_template(&ctx);
        if self.scanner.session.is_some()
            && self.error.as_deref() == Some(tr("Connect a process in Scanner first"))
        {
            self.error = None;
        }
        if let Some(doc) = &mut self.doc {
            doc.scripts.set_lua_timeout(self.settings.lua_timeout());
        }
        self.poll_consent_and_after_write(&ctx);
        if !self.closing
            && ctx.input(|i| i.viewport().close_requested())
            && self.must_ask(&Pending::Close)
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.request(Pending::Close, &ctx);
        }
        if !self
            .scanner
            .session
            .as_ref()
            .is_some_and(|s| s.is_writable())
        {
            self.hotkeys.disable();
        }
        let active = !self.scanner.range_open()
            && !self.scanner.pointers_open()
            && !self.scanner.classes_open()
            && !self.settings.open
            && self.project_dialog.is_none()
            && self.library.is_none()
            && self.pending.is_none()
            && self.consent.is_none()
            && self.draft.is_none()
            && self.doc.as_ref().is_none_or(|doc| {
                doc.dialog.is_none()
                    && doc.script_dialog.is_none()
                    && doc.hotkey_dialog.is_none()
                    && doc.batch_edit.is_none()
                    && doc.report.is_none()
                    && doc.repair.is_none()
                    && !doc.scripts.modal_open()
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
        let mut example = false;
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
                        self.agent_menu(ui);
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

            self.draw_session_bar(ui, &ctx);
        }
        self.agent_bar(ui);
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
                        doc.watches.status(ui);
                        doc.scripts.status(ui);
                        if self.hotkeys.enabled() {
                            let backend = self.hotkeys.backend().label();
                            ui.colored_label(ACCENT, format!("{} · {backend}", tr("Hotkeys")));
                            if let Some((msg, at)) = &self.hotkeys.last_event
                                && at.elapsed() < std::time::Duration::from_secs(4)
                            {
                                ui.colored_label(AMBER, msg);
                            }
                        }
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
        self.poll_consent_and_after_write(&ctx);
        if active && !was_busy {
            self.scanner.shortcuts(&ctx);
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let mut panes =
                self.workspace
                    .panes(ui, !self.scanner.hidden, self.scanner.nothing_found_yet());
            if let Some(scan) = &mut panes.scan {
                self.scanner.draw(scan);
                if let Some(request) = self.scanner.transfer.take() {
                    use scanner::Transfer;
                    match request {
                        Transfer::Connect => {
                            if let Some(doc) = &mut self.doc {
                                doc.watches.bind(self.scanner.session.as_ref());
                                doc.scripts.bind(self.scanner.session.as_ref());
                            }
                        }
                        Transfer::Batch(records) => {
                            if self.transfer(records) {
                                self.scanner.transferred(None);
                            }
                        }
                        Transfer::Single(index, record) => {
                            if self.transfer(vec![record]) {
                                self.scanner.transferred(Some(index));
                            }
                        }
                    }
                }
            }
            if let Some((address, kind)) = self.scanner.take_edit_request() {
                self.request_consent(ConsentAction::EditScanValue { address, kind });
            }
            let mut pending_consent: Option<ConsentAction> = None;
            let mut add_requested = false;
            if let Some(doc) = &mut self.doc {
                doc.watches.bind(self.scanner.session.as_ref());
                doc.scripts.bind(self.scanner.session.as_ref());
                if doc.poll_scripts(&ctx) {
                    self.scanner.visible.invalidate();
                }
                // Closing or switching the game stops the scripts instead.
                if self.pending.is_some() {
                    doc.batch = None;
                }
                doc.advance_batch(&ctx);
                doc.watches.tick(&panes.table.list);
                doc.sync_and_dispatch_hotkeys(
                    &ctx,
                    self.scanner.session.as_ref(),
                    &mut self.hotkeys,
                    active && doc.hotkey_dialog.is_none(),
                );
                if active {
                    doc.organization.shortcuts(&ctx);
                }
                doc.draw(
                    &mut panes.table,
                    find,
                    active
                        && !self.scanner.viewer.is_open()
                        && !self.scanner.watchpoint.is_open()
                        && !self.scanner.debugger.is_open()
                        && !self.scanner.insn_access.is_open()
                        && !self.scanner.commonality.is_open()
                        && !self.scanner.structure.is_open(),
                );
                if let Some(command) = doc.organization.pending.take() {
                    if matches!(command, organize::Command::Repair) {
                        if let Some(session) = doc.scripts.session() {
                            doc.search_repairs(&ctx, session);
                        }
                    } else if let Err(err) = doc.execute_command(command) {
                        self.error = Some(i18n::engine(&err));
                    }
                    ctx.request_repaint();
                }
                if let Some((at, kind)) = doc.browse.take() {
                    self.scanner.viewer.browse(at, kind);
                }
                if let Some(at) = doc.dissect.take() {
                    self.scanner.structure.open_at(at);
                }
                if let Some((at, kind)) = doc.find_pointers.take() {
                    self.scanner.open_pointer_scanner(at, kind);
                }
                if let Some((at, kind, access)) = doc.find_access.take()
                    && let Some(session) = self.scanner.session.as_ref().cloned()
                {
                    let size = memory::watch_size_for_kind(at, kind);
                    self.scanner.start_watchpoint(session, at, access, size);
                }
                if let Some(idx) = doc.request_script_toggle.take() {
                    let key = doc.table.entries.get(idx).map(cheat_star::Entry::key);
                    pending_consent = Some(ConsentAction::Scripts { toggle_key: key });
                } else if let Some(key) = doc.request_value_edit.take() {
                    if doc.watches.writable() {
                        doc.open_batch_edit(vec![key]);
                    } else {
                        pending_consent = Some(ConsentAction::EditTableValue { key });
                    }
                } else if let Some(key) = doc.request_value_freeze.take() {
                    pending_consent = Some(ConsentAction::FreezeTableValue { key });
                } else if let Some(keys) = doc.request_batch_edit.take() {
                    pending_consent = Some(ConsentAction::EditMultipleTableValues { keys });
                } else if let Some(rows::Request { keys, scripts }) = doc.request_rows.take() {
                    pending_consent = Some(ConsentAction::ActivateRows { keys, scripts });
                }
                if let Some(notice) = doc.notice.take() {
                    self.error = Some(notice);
                }
                add_requested = std::mem::take(&mut doc.add_requested);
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
                        add_requested = true;
                    }
                });
                ui.separator();
                ui.add_space((ui.available_height() * 0.22).max(0.));
                ui.vertical_centered(|ui| {
                    ui.colored_label(MUTED, tr("Add scan results or drop a .CT file here."));
                    if ui.button(tr("Explore the example")).clicked() {
                        example = true;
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
            if add_requested {
                self.draft = Some(self.new_draft());
            }
            if let Some(action) = pending_consent {
                self.request_consent(action);
            }
        });
        if !self.settings.open
            && self.project_dialog.is_none()
            && self.library.is_none()
            && self.pending.is_none()
            && self.consent.is_none()
            && self.draft.is_none()
            && self.doc.as_ref().is_none_or(|doc| {
                doc.dialog.is_none()
                    && doc.script_dialog.is_none()
                    && doc.report.is_none()
                    && doc.repair.is_none()
                    && !doc.scripts.modal_open()
            })
            && self.scanner.session.is_some()
            && let Some(action) = self.scanner.watchpoint.draw(&ctx)
        {
            match action {
                memory::WatchpointAction::OpenDisassembly(insn_addr) => {
                    self.scanner.viewer.browse_disasm(insn_addr);
                }
                memory::WatchpointAction::FindAccessedAddresses(insn_addr) => {
                    if let Some(session) = self.scanner.session.as_ref().cloned() {
                        self.scanner.start_instruction_access(session, insn_addr);
                    }
                }
                memory::WatchpointAction::Breakpoint(insn_addr) => {
                    if let Some(session) = self.scanner.session.as_ref().cloned() {
                        self.scanner.set_breakpoint(session, insn_addr);
                    }
                }
                memory::WatchpointAction::GenerateAobTemplate(insn_addr) => {
                    if let Some(session) = self.scanner.session.as_ref().cloned() {
                        self.request_injection_template(
                            &ctx,
                            session,
                            insn_addr,
                            cheat_star::compat::InjectionKind::Aob,
                        );
                    }
                }
            }
        }
        if !self.settings.open
            && self.project_dialog.is_none()
            && self.library.is_none()
            && self.pending.is_none()
            && self.consent.is_none()
            && self.draft.is_none()
            && self.doc.as_ref().is_none_or(|doc| {
                doc.dialog.is_none()
                    && doc.script_dialog.is_none()
                    && doc.report.is_none()
                    && doc.repair.is_none()
                    && !doc.scripts.modal_open()
            })
            && let Some(session) = self.scanner.session.as_ref().cloned()
            && let Some(action) = self.scanner.insn_access.draw(&ctx, &session)
        {
            match action {
                memory::InstructionAccessAction::OpenDisassembly(insn_addr) => {
                    self.scanner.viewer.browse_disasm(insn_addr);
                }
                memory::InstructionAccessAction::BrowseMemory { address, kind } => {
                    self.scanner.viewer.browse(address, kind);
                }
                memory::InstructionAccessAction::DissectStructures(bases) => {
                    self.scanner.structure.open_many(&bases);
                }
                memory::InstructionAccessAction::AddToTable(records) => {
                    self.transfer(records);
                }
                memory::InstructionAccessAction::ScanCommonalities {
                    instruction_label,
                    group1,
                    group2,
                } => {
                    self.scanner
                        .commonality
                        .open(instruction_label, group1, group2);
                }
            }
        }
        if !self.settings.open
            && self.project_dialog.is_none()
            && self.library.is_none()
            && self.pending.is_none()
            && self.consent.is_none()
            && self.draft.is_none()
            && self.doc.as_ref().is_none_or(|doc| {
                doc.dialog.is_none()
                    && doc.script_dialog.is_none()
                    && doc.report.is_none()
                    && doc.repair.is_none()
                    && !doc.scripts.modal_open()
            })
            && let Some(session) = self.scanner.session.as_ref().cloned()
            && let Some(action) = self.scanner.commonality.draw(&ctx, &session)
        {
            match action {
                memory::CommonalityAction::DissectStructures(bases) => {
                    self.scanner.structure.open_many(&bases);
                }
                memory::CommonalityAction::BrowseMemory { address, kind } => {
                    self.scanner.viewer.browse(address, kind);
                }
            }
        }
        self.collect_watchpoint_error(&ctx);
        if !self.settings.open
            && self.project_dialog.is_none()
            && self.library.is_none()
            && self.pending.is_none()
            && self.consent.is_none()
            && self.draft.is_none()
            && self.doc.as_ref().is_none_or(|doc| {
                doc.dialog.is_none()
                    && doc.script_dialog.is_none()
                    && doc.report.is_none()
                    && doc.repair.is_none()
                    && !doc.scripts.modal_open()
            })
            && let Some(session) = self.scanner.session.as_ref()
            && let Some(record) = self.scanner.viewer.draw(&ctx, session)
        {
            let address = record.address;
            if self.transfer(vec![record]) {
                self.remember_draft_kind(&address);
            }
        }
        if let Some(draft) = self.scanner.viewer.draft.take() {
            self.draft = Some(draft);
        }
        if let Some(base) = self.scanner.viewer.dissect.take() {
            self.scanner.structure.open_at(base);
        }
        if let Some(insn_addr) = self.scanner.viewer.find_accessed_addresses.take()
            && let Some(session) = self.scanner.session.as_ref().cloned()
        {
            self.scanner.start_instruction_access(session, insn_addr);
        }
        if let Some(address) = self.scanner.viewer.breakpoint.take()
            && let Some(session) = self.scanner.session.as_ref().cloned()
        {
            self.scanner.set_breakpoint(session, address);
        }
        if !self.settings.open
            && self.pending.is_none()
            && self.consent.is_none()
            && let Some(at) = self.scanner.debugger.draw(&ctx)
        {
            self.scanner.viewer.browse(at, cheat_star::scan::Kind::I32);
        }
        if let Some((insn_addr, kind)) = self.scanner.viewer.generate_template.take()
            && let Some(session) = self.scanner.session.as_ref().cloned()
        {
            self.request_injection_template(&ctx, session, insn_addr, kind);
        }
        if !self.settings.open
            && self.project_dialog.is_none()
            && self.library.is_none()
            && self.pending.is_none()
            && self.consent.is_none()
            && self.draft.is_none()
            && self.doc.as_ref().is_none_or(|doc| {
                doc.dialog.is_none()
                    && doc.script_dialog.is_none()
                    && doc.batch_edit.is_none()
                    && doc.report.is_none()
                    && doc.repair.is_none()
                    && !doc.scripts.modal_open()
            })
            && let Some(session) = self.scanner.session.as_ref()
            && let Some(record) = self.scanner.structure.draw(&ctx, session)
        {
            self.transfer(vec![record]);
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
            && self.consent.is_none()
            && let Some(draft) = &mut self.draft
            && let Some(action) = draft.draw(&ctx)
        {
            self.draft = None;
            if let watch::Action::Add(record) = action {
                let address = record.address;
                let remember = record.packed.is_none();
                if self.transfer(vec![record]) && remember {
                    self.remember_draft_kind(&address);
                }
            }
        }
        // Always: a window that is not drawn in one pass would close.
        if let Some(doc) = &mut self.doc {
            doc.scripts.draw_windows(&ctx);
        }
        if self.pending.is_none()
            && self.consent.is_none()
            && self.draft.is_none()
            && let Some(doc) = &mut self.doc
        {
            if active && report && doc.dialog.is_none() {
                doc.report = Some(report::Dialog::new(&doc.table));
            }
            doc.draw_dialog(&ctx);
            doc.draw_script_dialog(&ctx);
            doc.draw_hotkey_dialog(&ctx);
            doc.draw_batch_edit(&ctx);
            if !self.agent.runs_script() {
                doc.draw_repair(&ctx);
            }
            doc.draw_report(&ctx);
            doc.scripts.draw_dialogs(&ctx);
        }
        self.draw_template_wait(&ctx);
        self.settings_ui(&ctx);
        self.project_ui(&ctx);
        self.library_ui(&ctx);
        if self.pending.is_none() && self.consent.is_none() {
            let records = self.scanner.range_dialog(&ctx);
            if !records.is_empty() {
                self.transfer(records);
            }
        }
        if self.pending.is_none()
            && self.consent.is_none()
            && let Some(record) = self.scanner.pointer_dialog(&ctx)
        {
            self.transfer(vec![record]);
        }
        if self.pending.is_none()
            && self.consent.is_none()
            && let Some(record) = self.scanner.classes_dialog(&ctx)
        {
            self.transfer(vec![record]);
        }
        if self.pending.is_none() {
            self.draw_consent_modal(&ctx);
        }
        if let Some(process) = self.scanner.requested.take() {
            self.request(Pending::Process(process), &ctx);
        }
        if example {
            self.request(Pending::Example, &ctx);
        }
        self.draw_pending(&ctx);
    }
}

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.agent.close();
        self.settings.flush();
        if let Some(error) = &self.settings.warning {
            eprintln!("Cheat Star preferences: {error}");
        }
        if let Some(error) = self.settings.project_warning() {
            eprintln!("Cheat Star projects: {error}");
        }
    }

    /// Also runs while the window is minimized, as it often is during a game.
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        i18n::with_language(self.settings.language(), || self.serve_agents(ctx));
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.draw(ui);
    }
}

struct Editor {
    dialog: Option<value_editor::Dialog>,
    script_dialog: Option<script_editor::Dialog>,
    hotkey_dialog: Option<hotkeys::Dialog>,
    batch_edit: Option<editor::BatchEdit>,
    repair: Option<repair::Dialog>,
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
    dissect: Option<u64>,
    find_pointers: Option<(u64, Kind)>,
    find_access: Option<(u64, Kind, cheat_star::scan::WatchAccess)>,
    request_script_toggle: Option<usize>,
    request_value_edit: Option<usize>,
    request_value_freeze: Option<usize>,
    request_batch_edit: Option<Vec<usize>>,
    request_rows: Option<rows::Request>,
    batch: Option<rows::Batch>,
    /// Outcome of a command on rows, for the message of the window.
    notice: Option<String>,
    scroll_to_selected: bool,
    reveal_added: bool,
}

#[path = "desktop/editor.rs"]
mod editor;
#[path = "desktop/forms.rs"]
mod forms;
#[path = "desktop/repair.rs"]
mod repair;
#[path = "desktop/rows.rs"]
mod rows;
#[path = "desktop/scripts.rs"]
mod scripts;
#[cfg(test)]
#[path = "desktop/tests.rs"]
mod tests;
