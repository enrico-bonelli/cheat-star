//! Launch screen. Browsing the catalog is independent of activating a project.
use super::{Book, Change, Project};
use crate::desktop::{ACCENT, App, INK, MUTED, Pending, SURFACE, TEXT, filename, i18n::tr};
use eframe::egui::{
    self, Align, Align2, Button, Color32, FontId, Layout, Rect, RichText, ScrollArea, Sense,
    Stroke, Ui, UiBuilder, vec2,
};
use std::path::{Path, PathBuf};

const LINE: Color32 = Color32::from_rgb(50, 64, 82);
const HOVER: Color32 = Color32::from_rgb(40, 54, 72);

pub(crate) struct Home {
    preview: Option<usize>,
}

enum Action {
    Browse,
    New,
    Scan,
    Example,
    Workspace,
    Manage,
    Preferences,
    Library,
    Project(usize),
    Table(PathBuf, Option<usize>),
}

impl App {
    pub(crate) fn home_ui(&mut self, ui: &mut Ui, active: bool) {
        let home = self.home.as_mut().expect("start screen");
        let ctx = ui.ctx().clone();
        let mut action = None;
        egui::CentralPanel::no_frame()
            .frame(egui::Frame::new().fill(INK))
            .show(ui, |ui| {
                let area = ui.available_rect_before_wrap();
                let compact = area.height() < 580. || area.width() < 890.;
                let padding = if compact { 16. } else { 32. };
                let size = (area.size() - vec2(padding, padding) * 2.)
                    .min(vec2(980., 680.))
                    .max(vec2(1., 1.));
                let bounds = Rect::from_center_size(area.center(), size);
                let mut page = ui.new_child(UiBuilder::new().max_rect(bounds));
                ScrollArea::vertical()
                    .id_salt("start-page")
                    .show(&mut page, |ui| {
                        ui.set_min_width(ui.available_width());
                        let gap = if compact { 5. } else { 14. };
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("★").size(31.).color(ACCENT));
                            ui.label(RichText::new("Cheat Star").strong().color(TEXT).size(25.));
                            ui.colored_label(MUTED, env!("CARGO_PKG_VERSION"));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .button("⚙")
                                    .on_hover_text(tr("Preferences · Ctrl+,"))
                                    .clicked()
                                {
                                    action = Some(Action::Preferences);
                                }
                                if ui
                                    .button(tr("Manage projects"))
                                    .on_hover_text("Ctrl+P")
                                    .clicked()
                                {
                                    action = Some(Action::Manage);
                                }
                                if ui.button(tr("Library")).on_hover_text("Ctrl+B").clicked() {
                                    action = Some(Action::Library);
                                }
                            });
                        });
                        ui.add_space(gap);
                        quick_actions(ui, compact, &mut action);
                        ui.add_space(gap);
                        let height = (bounds.bottom() - ui.cursor().top() - gap - 43.).max(216.);
                        let width = ui.available_width();
                        let left = (width * 0.34).round();
                        let (body, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
                        let (mut projects, mut files) =
                            body.split_left_right_at_x(body.left() + left);
                        projects.max.x -= 5.;
                        files.min.x += 5.;
                        let book = &self.settings.projects;
                        let list = &book.catalog.projects;
                        section(ui, projects, |ui| {
                            home.projects(ui, book, &mut action);
                        });
                        section(ui, files, |ui| {
                            let project = home.preview.and_then(|i| list.get(i));
                            home.files(ui, project, &self.settings.prefs.recent, &mut action);
                        });
                        ui.add_space(gap);
                        ui.horizontal(|ui| {
                            ui.checkbox(
                                &mut self.settings.prefs.show_home,
                                tr("Show start screen at launch"),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button(tr("Workspace")).on_hover_text("Esc").clicked() {
                                    action = Some(Action::Workspace);
                                }
                            });
                        });
                    });
            });
        if !active {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            action = Some(Action::Workspace);
        }
        let Some(action) = action else {
            return;
        };
        match action {
            Action::Browse => {
                if let Some(path) = crate::desktop::picker().pick_file() {
                    self.request(Pending::Open(path), &ctx);
                }
            }
            Action::New => self.request(Pending::New, &ctx),
            Action::Scan => {
                self.home = None;
                self.scanner.focus_value();
            }
            Action::Example => self.request(Pending::Example, &ctx),
            Action::Workspace => self.home = None,
            Action::Manage => self.project_dialog = Some(Default::default()),
            Action::Library => self.open_library(),
            Action::Preferences => self.settings.open = true,
            Action::Project(i) => self.request(Pending::Project(Change::Switch(i)), &ctx),
            Action::Table(path, Some(project)) => {
                self.request(Pending::OpenIn(path, project), &ctx)
            }
            Action::Table(path, None) => self.request(Pending::Open(path), &ctx),
        }
        ctx.request_repaint();
    }
}

fn section(ui: &mut Ui, rect: Rect, contents: impl FnOnce(&mut Ui)) {
    ui.painter().rect_filled(rect, 9., SURFACE);
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect.shrink(14.)));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    contents(&mut child);
}

fn quick_actions(ui: &mut Ui, compact: bool, action: &mut Option<Action>) {
    let width = (ui.available_width() - 3. * ui.spacing().item_spacing.x) / 4.;
    let height = if compact { 50. } else { 64. };
    ui.horizontal(|ui| {
        for (text, shortcut, request) in [
            ("Open a table", "Ctrl+O", Action::Browse),
            ("New table", "Ctrl+N", Action::New),
            ("Value scanner", "Ctrl+L", Action::Scan),
            ("Explore the example", "", Action::Example),
        ] {
            let primary = matches!(request, Action::Browse);
            let label = RichText::new(tr(text))
                .strong()
                .size(if compact { 14. } else { 16. })
                .color(if primary { INK } else { TEXT });
            let mut button = Button::new(label).corner_radius(8.);
            if !compact && !shortcut.is_empty() {
                button = button.right_text(
                    RichText::new(shortcut)
                        .monospace()
                        .size(12.)
                        .color(if primary { INK } else { MUTED }),
                );
            }
            if primary {
                button = button.fill(ACCENT);
            }
            let response = ui.add_sized([width, height], button);
            if response.clicked() {
                *action = Some(request);
            }
            if !shortcut.is_empty() {
                response.on_hover_text(shortcut);
            }
        }
    });
}

impl Home {
    pub(in crate::desktop::settings) fn new(book: &Book) -> Self {
        Self {
            preview: (!book.catalog.projects.is_empty()).then_some(0),
        }
    }

    fn projects(&mut self, ui: &mut Ui, book: &Book, action: &mut Option<Action>) {
        ui.horizontal(|ui| {
            ui.heading(tr("Recent projects"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !book.catalog.projects.is_empty()
                    && ui.button("+").on_hover_text(tr("Create project")).clicked()
                {
                    *action = Some(Action::Manage);
                }
            });
        });
        ui.separator();
        let items = &book.catalog.projects;
        if book.read_error.is_some() {
            ui.colored_label(
                Color32::LIGHT_RED,
                tr("Cannot read projects. The file was left unchanged."),
            );
        } else if items.is_empty() {
            ui.colored_label(
                MUTED,
                tr("Group your tables by game and save your scanner settings."),
            );
            ui.add_space(6.);
            if crate::desktop::primary(ui, tr("Create project")).clicked() {
                *action = Some(Action::Manage);
            }
        } else {
            let width = ui.available_width();
            let global =
                Button::selectable(self.preview.is_none(), tr("No project")).right_text("");
            if ui.add_sized([width, 30.], global).clicked() {
                self.preview = None;
            }
            ScrollArea::vertical().id_salt("project-preview").show_rows(
                ui,
                36.,
                items.len(),
                |ui, range| {
                    for i in range {
                        let p = &items[i];
                        let selected = self.preview == Some(i);
                        let button = Button::selectable(
                            selected,
                            RichText::new(&p.name).size(15.).color(if selected {
                                ACCENT
                            } else {
                                TEXT
                            }),
                        )
                        .right_text(
                            RichText::new(format!("{} CT", p.tables.len()))
                                .size(12.)
                                .color(MUTED),
                        )
                        .truncate();
                        if ui
                            .add_sized([ui.available_width(), 36.], button)
                            .on_hover_text(&p.name)
                            .clicked()
                        {
                            self.preview = Some(i);
                        }
                    }
                },
            );
        }
    }

    fn files(
        &self,
        ui: &mut Ui,
        project: Option<&Project>,
        global: &[PathBuf],
        action: &mut Option<Action>,
    ) {
        let mut recent = global;
        if let (Some(p), Some(i)) = (project, self.preview) {
            recent = &p.recent;
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if crate::desktop::primary(ui, tr("Open project")).clicked() {
                        *action = Some(Action::Project(i));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(&p.name).heading()).truncate())
                            .on_hover_text(&p.name);
                    });
                });
            });
        } else {
            ui.heading(tr("Recent files"));
        }
        ui.separator();
        ScrollArea::vertical()
            .id_salt(("start-files", self.preview))
            .show(ui, |ui| {
                if let Some(p) = project {
                    ui.colored_label(ACCENT, tr("Linked tables"));
                    if p.tables.is_empty() {
                        ui.colored_label(MUTED, tr("Open this project to link your first table."));
                    } else {
                        self.rows(ui, &p.tables, action);
                    }
                    if !recent.is_empty() {
                        ui.add_space(5.);
                        ui.colored_label(ACCENT, tr("Recent files"));
                    }
                } else if recent.is_empty() {
                    let height = ui.available_height().max(110.);
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
                    let painter = ui.painter();
                    painter.rect_filled(rect, 8., if response.hovered() { HOVER } else { INK });
                    painter.rect_stroke(rect, 8., Stroke::new(1., LINE), egui::StrokeKind::Inside);
                    let center = rect.center() - vec2(0., 27.);
                    painter.arrow(
                        center - vec2(0., 11.),
                        vec2(0., 18.),
                        Stroke::new(2., ACCENT),
                    );
                    painter.line_segment(
                        [center + vec2(-10., 11.), center + vec2(10., 11.)],
                        Stroke::new(2., ACCENT),
                    );
                    painter.text(
                        rect.center() + vec2(0., 4.),
                        Align2::CENTER_CENTER,
                        tr("Drop a .CT file here"),
                        FontId::proportional(17.),
                        TEXT,
                    );
                    painter.text(
                        rect.center() + vec2(0., 26.),
                        Align2::CENTER_CENTER,
                        tr("or click to browse"),
                        FontId::proportional(13.),
                        MUTED,
                    );
                    if response
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        *action = Some(Action::Browse);
                    }
                }
                self.rows(ui, recent, action);
            });
    }

    fn rows(&self, ui: &mut Ui, paths: &[PathBuf], action: &mut Option<Action>) {
        if paths.is_empty() {
            return;
        }
        // Keep large link lists cheap. Both lists share the same vertical scroll area.
        let spacing = ui.spacing().item_spacing.y;
        let stride = 44. + spacing;
        let size = vec2(ui.available_width(), stride * paths.len() as f32 - spacing);
        let (id, area) = ui.allocate_space(size);
        let visible = area.intersect(ui.clip_rect());
        if !visible.is_positive() {
            return;
        }
        let first = ((visible.top() - area.top()) / stride).floor() as usize;
        let last = ((visible.bottom() - area.top()) / stride).ceil() as usize;
        for (i, path) in paths.iter().enumerate().take(last).skip(first) {
            let origin = area.min + vec2(0., i as f32 * stride);
            let row = Rect::from_min_size(origin, vec2(area.width(), 44.));
            let response = ui.interact(row, id.with(i), Sense::click());
            if file_row(ui, row, response, path) {
                *action = Some(Action::Table(path.clone(), self.preview));
            }
        }
    }
}

fn file_row(ui: &mut Ui, rect: Rect, response: egui::Response, path: &Path) -> bool {
    let painter = ui.painter();
    if response.hovered() || response.has_focus() {
        painter.rect_filled(rect, 6., HOVER);
    }
    let icon = Rect::from_center_size(rect.left_center() + vec2(22., 0.), vec2(32., 32.));
    painter.rect_filled(icon, 6., Color32::from_rgb(28, 66, 69));
    painter.text(
        icon.center(),
        Align2::CENTER_CENTER,
        "CT",
        FontId::monospace(13.),
        ACCENT,
    );
    let tip = rect.right_center() - vec2(12., 0.);
    for dy in [-4., 4.] {
        painter.line_segment([tip - vec2(4., dy), tip], Stroke::new(1.6, MUTED));
    }
    let text = Rect::from_min_max(rect.min + vec2(49., 3.), rect.max - vec2(30., 0.));
    let mut child = ui.new_child(UiBuilder::new().max_rect(text));
    child.spacing_mut().item_spacing.y = 1.;
    child.add(
        egui::Label::new(RichText::new(filename(path)).size(15.).color(TEXT))
            .selectable(false)
            .truncate(),
    );
    if let Some(parent) = path.parent() {
        child.add(
            egui::Label::new(
                RichText::new(parent.to_string_lossy())
                    .size(12.)
                    .color(MUTED),
            )
            .selectable(false)
            .truncate(),
        );
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(path.display().to_string())
        .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{
        EXAMPLE,
        settings::Settings,
        tests::{click, frame, label, shortcut},
    };
    use egui::{Context, Key, Modifiers};
    use std::fs;
    use tempfile::tempdir;

    fn start(dir: &Path) -> (App, Context) {
        let settings = Settings::from_path(
            Some(dir.join("settings.json")),
            crate::desktop::i18n::Language::Italian,
        );
        let mut app = App::from_settings(settings);
        let ctx = Context::default();
        crate::desktop::style(&ctx);
        frame(&ctx, &mut app, vec![]);
        (app, ctx)
    }

    fn catalog(dir: &Path) {
        let (mut app, _) = start(dir);
        let global = dir.join("global.CT");
        fs::write(&global, EXAMPLE).unwrap();
        app.open(global);
        app.change_project(Change::Create("Europa".into()));
        let link = dir.join("gold.CT");
        fs::write(&link, EXAMPLE).unwrap();
        let p = &mut app.settings.projects.catalog.projects[0];
        p.link(&link).unwrap();
        p.link(&dir.join("missing.CT")).unwrap();
        app.scanner.limit_mib = Some(108);
        app.change_project(Change::Create("Stellaris".into()));
        let recent = dir.join("research.CT");
        fs::write(&recent, EXAMPLE).unwrap();
        app.open(recent);
        app.settings.flush();
    }

    #[test]
    fn preview_is_inert_and_link_opens_in_the_right_project() {
        let dir = tempdir().unwrap();
        catalog(dir.path());
        let (mut app, ctx) = start(dir.path());
        let output = frame(&ctx, &mut app, vec![]);
        for name in [
            "Progetti recenti",
            "Tabelle collegate",
            "research.CT",
            "Apri progetto",
            "Area di lavoro",
        ] {
            assert!(label(&output, name).is_some(), "{name}");
        }
        click(&ctx, &mut app, "Europa");
        assert!(app.settings.project_name().is_none());
        assert_eq!(app.settings.projects.catalog.projects[0].name, "Stellaris");
        assert!(app.doc.is_none() && app.scanner.session.is_none());
        click(&ctx, &mut app, "missing.CT");
        assert!(app.error.is_some() && app.home.is_some());
        assert!(app.settings.project_name().is_none());
        assert_eq!(app.settings.projects.catalog.projects[0].name, "Stellaris");
        click(&ctx, &mut app, "gold.CT");
        assert_eq!(app.settings.project_name(), Some("Europa"));
        assert!(app.home.is_none() && app.error.is_none());
        assert_eq!(app.scanner.limit_mib, Some(108));
        assert!(app.scanner.session.is_none());
        assert_eq!(app.settings.history(), [dir.path().join("gold.CT")]);
        assert_eq!(app.settings.prefs.recent, [dir.path().join("global.CT")]);
        assert_eq!(app.doc.unwrap().table.to_xml().unwrap(), EXAMPLE);
    }

    #[test]
    fn global_and_project_recents_open_in_their_own_context() {
        let dir = tempdir().unwrap();
        catalog(dir.path());
        let (mut app, ctx) = start(dir.path());
        click(&ctx, &mut app, "Senza progetto");
        click(&ctx, &mut app, "global.CT");
        assert!(app.home.is_none() && app.settings.project_name().is_none());
        assert_eq!(app.doc.unwrap().path, Some(dir.path().join("global.CT")));
        let (mut app, ctx) = start(dir.path());
        click(&ctx, &mut app, "research.CT");
        assert_eq!(app.settings.project_name(), Some("Stellaris"));
        assert_eq!(app.doc.unwrap().path, Some(dir.path().join("research.CT")));
        let (mut app, ctx) = start(dir.path());
        click(&ctx, &mut app, "Apri progetto");
        assert!(app.home.is_none() && app.doc.is_none() && app.scanner.session.is_none());
        assert_eq!(app.settings.project_name(), Some("Stellaris"));
    }

    #[test]
    fn empty_start_and_shortcuts_leave_no_preview_behind() {
        let dir = tempdir().unwrap();
        let (mut app, ctx) = start(dir.path());
        let output = frame(&ctx, &mut app, vec![]);
        for name in [
            "Apri tabella",
            "Nuova tabella",
            "Scanner valori",
            "Esplora l’esempio",
            "Crea progetto",
            "Trascina qui un file .CT",
        ] {
            assert!(label(&output, name).is_some(), "{name}");
        }
        click(&ctx, &mut app, "Esplora l’esempio");
        assert!(app.home.is_none());
        assert_eq!(app.doc.unwrap().table.to_xml().unwrap(), EXAMPLE);
        let (mut app, ctx) = start(dir.path());
        shortcut(&ctx, &mut app, Key::N, Modifiers::COMMAND);
        assert!(app.home.is_none() && app.doc.unwrap().table.entries.is_empty());
        let (mut app, ctx) = start(dir.path());
        app.scanner.hidden = true;
        shortcut(&ctx, &mut app, Key::L, Modifiers::COMMAND);
        assert!(app.home.is_none() && !app.scanner.hidden);
        let (mut app, ctx) = start(dir.path());
        shortcut(&ctx, &mut app, Key::Escape, Modifiers::NONE);
        assert!(app.home.is_none() && app.doc.is_none());
    }

    #[test]
    fn dropping_a_table_bypasses_the_preview_and_preserves_global_history() {
        #[derive(Debug)]
        struct DropFile(PathBuf);
        impl egui::DroppedFile for DropFile {
            fn path(&self) -> &Path {
                &self.0
            }
            fn bytes(&self) -> Result<Vec<u8>, String> {
                fs::read(&self.0).map_err(|e| e.to_string())
            }
        }
        let dir = tempdir().unwrap();
        catalog(dir.path());
        let (mut app, ctx) = start(dir.path());
        let path = dir.path().join("gold.CT");
        let input = egui::RawInput {
            dropped_files: vec![std::sync::Arc::new(DropFile(path.clone()))],
            ..Default::default()
        };
        ctx.run_ui(input, |ui| app.draw(ui)).textures_delta.clear();
        assert!(app.home.is_none() && app.settings.project_name().is_none());
        assert_eq!(
            app.settings.history(),
            [path.clone(), dir.path().join("global.CT")]
        );
        assert_eq!(app.doc.unwrap().path, Some(path));
    }

    #[test]
    fn startup_choice_can_be_reversed_in_preferences() {
        let dir = tempdir().unwrap();
        let (mut app, ctx) = start(dir.path());
        let choice = "Mostra la schermata iniziale all’avvio";
        click(&ctx, &mut app, choice);
        app.settings.flush();
        let (mut app, ctx) = start(dir.path());
        assert!(app.home.is_none());
        click(&ctx, &mut app, "⚙");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, choice);
        click(&ctx, &mut app, "Fine");
        let (app, _) = start(dir.path());
        assert!(app.home.is_some());
    }
}
