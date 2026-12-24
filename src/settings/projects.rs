//! Game-specific settings. Files are linked by path and never owned by a project.
mod home;
use super::{RECENT_LIMIT, Settings, Workspace, paths, read_json, sanitize_paths, write_json};
use crate::{App, Pending, i18n::tr, scanner::Preset};
use anyhow::{Result, ensure};
use eframe::egui::{self, Context, Ui};
pub(crate) use home::Home;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 4 * 1024 * 1024;
const NAME_LEN: usize = 64;

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Panels {
    split: Workspace,
    hide_scanner: bool,
    show_monitor: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Project {
    name: String,
    #[serde(default)]
    filter: String,
    #[serde(default)]
    scanner: Preset,
    #[serde(default)]
    panels: Panels,
    #[serde(default, with = "paths")]
    tables: Vec<PathBuf>,
    #[serde(default, with = "paths")]
    recent: Vec<PathBuf>,
}

impl Project {
    fn link(&mut self, path: &Path) -> Result<()> {
        let path = std::path::absolute(path)?;
        if !self.tables.contains(&path) {
            self.tables.push(path);
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Catalog {
    version: u8,
    projects: Vec<Project>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            version: 1,
            projects: Vec::new(),
        }
    }
}

#[derive(Default)]
pub(super) struct Book {
    catalog: Catalog,
    path: Option<PathBuf>,
    // Most recently activated project comes first. Startup stays unconnected.
    active: bool,
    dirty: bool,
    read_error: Option<String>,
    write_error: Option<String>,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= NAME_LEN && !name.chars().any(char::is_control)
}

impl Book {
    pub(super) fn library_links(&self) -> std::collections::BTreeMap<PathBuf, Vec<String>> {
        let mut links = std::collections::BTreeMap::new();
        for project in &self.catalog.projects {
            for path in &project.tables {
                links
                    .entry(path.clone())
                    .or_insert_with(Vec::new)
                    .push(project.name.clone());
            }
        }
        links
    }

    pub(super) fn link_active(&mut self, path: &Path) -> Result<()> {
        ensure!(self.active, "No active project");
        self.catalog.projects[0].link(path)?;
        self.dirty = true;
        self.flush();
        Ok(())
    }

    pub(super) fn load(settings: Option<&Path>, remember: bool) -> Self {
        let Some(path) = settings.map(|p| p.with_file_name("projects.json")) else {
            return Self {
                read_error: Some("Missing configuration directory".into()),
                ..Self::default()
            };
        };
        let mut book = Self {
            path: Some(path.clone()),
            ..Self::default()
        };
        match Self::read(&path) {
            Ok(catalog) => book.catalog = catalog,
            Err(e) => book.read_error = Some(format!("{err} — {e}", err = path.display())),
        }
        if !remember {
            book.clear_history();
        }
        book
    }

    fn read(path: &Path) -> Result<Catalog> {
        let mut catalog: Catalog = read_json(path, MAX_BYTES)?;
        ensure!(catalog.version == 1, "Unknown project format");
        let mut names = std::collections::BTreeSet::new();
        for project in &mut catalog.projects {
            project.name = project.name.trim().to_owned();
            ensure!(
                valid_name(&project.name) && names.insert(project.name.to_lowercase()),
                "Invalid or duplicate project name"
            );
            ensure!(
                project.filter.chars().count() <= NAME_LEN
                    && !project.filter.chars().any(char::is_control),
                "Invalid process filter"
            );
            project.scanner.validate();
            project.panels.split.validate();
            sanitize_paths(&mut project.recent, RECENT_LIMIT);
            let mut seen = std::collections::BTreeSet::new();
            project
                .tables
                .retain(|p| p.is_absolute() && seen.insert(p.clone()));
        }
        Ok(catalog)
    }

    pub(super) fn active(&self) -> bool {
        self.active
    }

    pub(super) fn clear_layouts(&mut self) {
        for p in &mut self.catalog.projects {
            self.dirty |= p.panels != Panels::default();
            p.panels = Panels::default();
        }
    }

    pub(super) fn clear_history(&mut self) {
        for p in &mut self.catalog.projects {
            self.dirty |= !p.recent.is_empty();
            p.recent.clear();
        }
    }

    pub(super) fn needs_save(&self) -> bool {
        self.dirty && self.write_error.is_none() && self.read_error.is_none()
    }

    pub(super) fn flush(&mut self) {
        if self.dirty
            && self.read_error.is_none()
            && let Some(path) = &self.path
        {
            match write_json(&self.catalog, path, MAX_BYTES) {
                Ok(()) => {
                    self.dirty = false;
                    self.write_error = None;
                }
                Err(e) => self.write_error = Some(format!("{} — {e}", path.display())),
            }
        }
    }

    fn available(&self, name: &str, renaming: bool) -> bool {
        let key = name.trim().to_lowercase();
        valid_name(name.trim())
            && !self
                .catalog
                .projects
                .iter()
                .skip(usize::from(renaming))
                .any(|p| p.name.to_lowercase() == key)
    }
}

impl Settings {
    pub(super) fn history(&self) -> &[PathBuf] {
        if self.projects.active {
            &self.projects.catalog.projects[0].recent
        } else {
            &self.prefs.recent
        }
    }

    pub(super) fn history_mut(&mut self) -> &mut Vec<PathBuf> {
        if self.projects.active {
            self.projects.dirty = true;
            &mut self.projects.catalog.projects[0].recent
        } else {
            &mut self.prefs.recent
        }
    }

    pub(crate) fn project_name(&self) -> Option<&str> {
        self.projects
            .active
            .then(|| self.projects.catalog.projects[0].name.as_str())
    }

    pub(crate) fn project_warning(&self) -> Option<&str> {
        self.projects.write_error.as_deref()
    }
}

pub(crate) enum Change {
    Create(String),
    Switch(usize),
    Leave,
    Delete,
}

impl App {
    fn panels(&self) -> Panels {
        if !self.settings.prefs.restore_layout {
            return Panels::default();
        }
        Panels {
            split: self.workspace,
            hide_scanner: self.scanner.hidden,
            show_monitor: self.live.open,
        }
    }

    pub(super) fn capture_project(&mut self) {
        let panels = self.panels();
        let book = &mut self.settings.projects;
        if book.active {
            let current = &mut book.catalog.projects[0];
            let preset = self.scanner.preset();
            if current.scanner != preset || current.panels != panels {
                current.scanner = preset;
                current.panels = panels;
                book.dirty = true;
            }
        }
    }

    pub(crate) fn change_project(&mut self, change: Change) {
        self.home = None;
        self.capture_project();
        let book = &mut self.settings.projects;
        let items = &mut book.catalog.projects;
        match change {
            Change::Create(name) => {
                items.insert(
                    0,
                    Project {
                        name,
                        ..Default::default()
                    },
                );
                book.dirty = true;
                if !book.active {
                    // Adopt an existing workspace without discarding in-progress edits.
                    book.active = true;
                    self.capture_project();
                    self.settings.flush();
                    return;
                }
            }
            Change::Switch(i) => {
                items[..=i].rotate_right(1);
                book.active = true;
                book.dirty |= i != 0;
            }
            Change::Leave => book.active = false,
            Change::Delete => {
                items.remove(0);
                book.active = false;
                book.dirty = true;
            }
        }
        let prefs = &self.settings.prefs;
        let panels = if book.active {
            let project = &items[0];
            self.scanner.load_preset(project.scanner, &project.filter);
            if prefs.restore_layout {
                project.panels
            } else {
                Panels::default()
            }
        } else {
            self.scanner.load_preset(
                Preset {
                    limit_mib: prefs.limit_mib,
                    ..Default::default()
                },
                "",
            );
            Panels {
                split: prefs.layout.panels,
                hide_scanner: prefs.layout.hide_scanner,
                show_monitor: prefs.layout.show_monitor,
            }
        };
        self.doc = None;
        self.error = None;
        self.workspace = panels.split;
        self.scanner.hidden = panels.hide_scanner;
        self.live = Default::default();
        if panels.show_monitor {
            self.live.toggle();
        }
        self.settings.flush();
    }
}

#[derive(Default)]
pub(crate) struct Dialog {
    name: String,
    rename: Option<String>,
    deleting: bool,
    recent: bool,
    error: Option<String>,
}

enum Action {
    Change(Change),
    Open(PathBuf),
    Close,
}

impl App {
    pub(crate) fn project_ui(&mut self, ctx: &Context) {
        if self.pending.is_some() {
            return;
        }
        let Some(mut dialog) = self.project_dialog.take() else {
            return;
        };
        let mut action = None;
        let response = egui::Modal::new("projects".into()).show(ctx, |ui| {
            ui.set_width(624.);
            ui.horizontal(|ui| {
                ui.heading(tr("Game projects"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(tr("Done")).clicked() {
                        action = Some(Action::Close);
                    }
                });
            });
            ui.separator();
            let book = &mut self.settings.projects;
            if let Some(reason) = &book.read_error {
                let message = tr("Cannot read projects. The file was left unchanged.");
                ui.colored_label(egui::Color32::LIGHT_RED, message);
                ui.label(reason);
                return;
            }
            if let Some(reason) = &book.write_error {
                ui.colored_label(egui::Color32::LIGHT_RED, reason);
            }
            let busy = self.scanner.busy();
            ui.allocate_ui_with_layout(egui::vec2(624., 284.), egui::Layout::left_to_right(egui::Align::Min), |ui| {
                ui.allocate_ui_with_layout(egui::vec2(188., 284.), egui::Layout::top_down(egui::Align::Min), |ui| {
                    dialog.list(ui, book, busy, &mut action);
                });
                ui.separator();
                ui.vertical(|ui| {
                    let current = self.doc.as_ref().and_then(|d| d.path.as_deref());
                    dialog.details(ui, book, &mut self.scanner, current, &mut action);
                });
            });
            if let Some(err) = &dialog.error {
                ui.colored_label(egui::Color32::LIGHT_RED, err);
            }
            ui.separator();
            let notice = if busy {
                tr("Wait for the scan to finish before changing projects.")
            } else {
                tr("Switching or leaving closes the table, disconnects the game and clears scan results.")
            };
            ui.weak(notice);
        });
        if response.should_close() && action.is_none() {
            action = Some(Action::Close);
        }
        match action {
            Some(Action::Close) => self.settings.flush(),
            Some(Action::Open(path)) => self.request(Pending::Open(path), ctx),
            Some(Action::Change(change)) => {
                self.project_dialog = Some(Dialog::default());
                if !self.settings.projects.active && matches!(change, Change::Create(_)) {
                    self.change_project(change);
                } else {
                    self.request(Pending::Project(change), ctx);
                }
                ctx.request_repaint();
            }
            None => self.project_dialog = Some(dialog),
        }
    }
}

impl Dialog {
    fn list(&mut self, ui: &mut Ui, book: &Book, busy: bool, action: &mut Option<Action>) {
        ui.strong(tr("Projects"));
        egui::ScrollArea::vertical()
            .id_salt("game-list")
            .max_height(155.)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if book.catalog.projects.is_empty() {
                    ui.weak(tr("No projects yet."));
                }
                for (i, p) in book.catalog.projects.iter().enumerate() {
                    let active = book.active && i == 0;
                    let button = egui::Button::selectable(active, &p.name)
                        .truncate()
                        .min_size(egui::vec2(174., 26.));
                    if ui
                        .add_enabled(!busy, button)
                        .on_hover_text(&p.name)
                        .clicked()
                        && !active
                    {
                        *action = Some(Action::Change(Change::Switch(i)));
                    }
                }
            });
        ui.separator();
        let name = ui.add(
            egui::TextEdit::singleline(&mut self.name)
                .hint_text(tr("New game name"))
                .char_limit(NAME_LEN)
                .desired_width(178.),
        );
        let valid = book.available(&self.name, false);
        if !self.name.trim().is_empty() && !valid {
            ui.small(tr("Choose a unique name."));
        }
        let create = ui.add_enabled(
            valid && !busy,
            egui::Button::new(
                egui::RichText::new(tr("Create project"))
                    .color(crate::INK)
                    .strong(),
            )
            .fill(crate::ACCENT)
            .min_size(egui::vec2(186., 26.)),
        );
        if create.clicked()
            || (valid
                && !busy
                && name.lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter)))
        {
            *action = Some(Action::Change(Change::Create(self.name.trim().into())));
        }
    }

    fn details(
        &mut self,
        ui: &mut Ui,
        book: &mut Book,
        scanner: &mut crate::scanner::Scanner,
        current: Option<&Path>,
        action: &mut Option<Action>,
    ) {
        let busy = scanner.busy();
        ui.set_width(406.);
        if !book.active {
            ui.add_space(28.);
            ui.heading(tr("One workspace per game"));
            ui.label(tr(
                "Choose a project or create one from the current workspace.",
            ));
            ui.add_space(10.);
            ui.label(tr(
                "Link tables and keep separate recent files, scanner options and panel layouts.",
            ));
            ui.weak(tr(
                "Projects never save scan values, memory or process IDs.",
            ));
            return;
        }
        if self.deleting {
            ui.heading(tr("Delete this project?"));
            ui.label(&book.catalog.projects[0].name);
            ui.label(tr(
                "This removes links and history. Table files stay on disk.",
            ));
            ui.horizontal(|ui| {
                if ui.button(tr("Cancel")).clicked() {
                    self.deleting = false;
                }
                if ui
                    .add_enabled(!busy, egui::Button::new(tr("Delete project")))
                    .clicked()
                {
                    *action = Some(Action::Change(Change::Delete));
                }
            });
            return;
        }
        if let Some(name) = &mut self.rename {
            let input = ui.add(egui::TextEdit::singleline(name).char_limit(NAME_LEN));
            let valid = book.available(name, true);
            let mut finish = false;
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(valid, egui::Button::new(tr("Apply")))
                    .clicked()
                    || (valid
                        && input.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                {
                    book.catalog.projects[0].name = name.trim().to_owned();
                    book.dirty = true;
                    finish = true;
                }
                if ui.button(tr("Cancel")).clicked() {
                    finish = true;
                }
                if !valid {
                    ui.weak(tr("Choose a unique name."));
                }
            });
            if finish {
                self.rename = None;
            }
            return;
        }
        let project = &mut book.catalog.projects[0];
        ui.horizontal(|ui| {
            ui.add_sized(
                [144., 26.],
                egui::Label::new(
                    egui::RichText::new(&project.name)
                        .strong()
                        .color(crate::ACCENT),
                )
                .truncate(),
            )
            .on_hover_text(&project.name);
            if ui.small_button(tr("Rename")).clicked() {
                self.rename = Some(project.name.clone());
            }
            if ui
                .add_enabled(!busy, egui::Button::new(tr("Leave project")).small())
                .clicked()
            {
                *action = Some(Action::Change(Change::Leave));
            }
            if ui.small_button(tr("Delete")).clicked() {
                self.deleting = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label(tr("Process filter"));
            if ui
                .add(
                    egui::TextEdit::singleline(&mut project.filter)
                        .hint_text(tr("Optional game name"))
                        .char_limit(NAME_LEN)
                        .desired_width(243.),
                )
                .changed()
            {
                scanner.set_filter(&project.filter);
                book.dirty = true;
            }
        });
        let preset = project.scanner;
        let mode = if preset.between {
            tr("Between")
        } else {
            tr("Exact")
        };
        let align = if preset.unaligned {
            tr(" · unaligned")
        } else {
            ""
        };
        ui.small(format!(
            "{} · {mode}{align} · {} MiB",
            tr(preset.kind.name()),
            preset.limit_mib
        ))
        .on_hover_text(tr("Scanner options and panels are saved automatically."));
        ui.separator();
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.recent, false, tr("Linked tables"));
            ui.selectable_value(&mut self.recent, true, tr("Recent files"));
        });

        self.files(ui, project, current, &mut book.dirty, action);
    }

    fn files(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        current: Option<&Path>,
        dirty: &mut bool,
        action: &mut Option<Action>,
    ) {
        let mut add = None;
        if self.recent {
            if ui
                .add_enabled(
                    !project.recent.is_empty(),
                    egui::Button::new(tr("Clear recent tables")),
                )
                .clicked()
            {
                project.recent.clear();
                *dirty = true;
            }
        } else {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        current.is_some(),
                        egui::Button::new(tr("Link current table")),
                    )
                    .on_disabled_hover_text(tr("Open or save a table first."))
                    .clicked()
                {
                    add = current.map(Path::to_owned);
                }
                if ui.button(tr("Browse…")).clicked() {
                    add = crate::picker().pick_file();
                }
            });
        }
        let paths = if self.recent {
            &mut project.recent
        } else {
            &mut project.tables
        };
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt(("project-tables", self.recent, &project.name))
            .max_height(105.)
            .auto_shrink([false, false])
            .show_rows(ui, 26., paths.len(), |ui, range| {
                if paths.is_empty() {
                    ui.weak(if self.recent {
                        tr("No recent tables")
                    } else {
                        tr("No linked tables.")
                    });
                }
                for i in range {
                    let path = &paths[i];
                    ui.horizontal(|ui| {
                        if ui
                            .add_sized(
                                [269., 26.],
                                egui::Button::new(crate::filename(path)).truncate(),
                            )
                            .on_hover_text(path.display().to_string())
                            .clicked()
                        {
                            *action = Some(Action::Open(path.clone()));
                        }
                        if self.recent && ui.small_button(tr("Link")).clicked() {
                            add = Some(path.clone());
                        }
                        if ui
                            .small_button(if self.recent { "×" } else { tr("Unlink") })
                            .on_hover_text(tr("Remove from list"))
                            .clicked()
                        {
                            remove = Some(i);
                        }
                    });
                }
            });
        if let Some(i) = remove {
            paths.remove(i);
            *dirty = true;
        }
        if let Some(path) = add {
            self.error = project.link(&path).err().map(|e| e.to_string());
            if self.error.is_none() {
                *dirty = true;
                self.recent = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        EXAMPLE,
        tests::{click, frame, label, shortcut},
    };
    use cheat_star::scan::Kind;
    use egui::{Event, Key, Modifiers};
    use std::{
        fs,
        os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    };
    use tempfile::tempdir;

    fn start(dir: &Path) -> App {
        App::from_settings(Settings::from_path(Some(dir.join("settings.json"))))
    }

    fn manager(app: &mut App, ctx: &Context) {
        frame(ctx, app, vec![]);
        shortcut(ctx, app, Key::P, Modifiers::COMMAND);
        frame(ctx, app, vec![]);
        let output = frame(ctx, app, vec![]);
        assert!(label(&output, "Progetti di gioco").is_some());
        assert!(label(&output, "Fine").is_some());
    }

    #[test]
    fn link_and_reopen_from_the_project_manager() {
        let temp = tempdir().unwrap();
        let dir = temp.path();
        let file = dir.join("risorse.CT");
        fs::write(&file, EXAMPLE).unwrap();
        let mut app = start(dir);
        app.open(file.clone());
        let ctx = Context::default();
        manager(&mut app, &ctx);
        click(&ctx, &mut app, "Nome del gioco");
        frame(&ctx, &mut app, vec![Event::Text("Partita 1".into())]);
        click(&ctx, &mut app, "Crea progetto");
        assert_eq!(app.settings.project_name(), Some("Partita 1"));
        assert_eq!(app.doc.as_ref().unwrap().path.as_ref(), Some(&file));
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Collega tabella aperta");
        click(&ctx, &mut app, "Fine");
        assert!(app.settings.history().is_empty());

        let mut app = start(dir);
        let ctx = Context::default();
        assert!(app.doc.is_none() && app.settings.project_name().is_none());
        manager(&mut app, &ctx);
        click(&ctx, &mut app, "Partita 1");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "risorse.CT");
        assert!(app.project_dialog.is_none());
        assert_eq!(app.settings.history(), std::slice::from_ref(&file));
        assert_eq!(app.doc.as_ref().unwrap().path.as_ref(), Some(&file));
    }

    #[test]
    fn switching_requires_confirmation_and_cancel_keeps_edits() {
        let temp = tempdir().unwrap();
        let file = temp.path().join("demo.CT");
        fs::write(&file, EXAMPLE).unwrap();
        let mut app = start(temp.path());
        app.change_project(Change::Create("First".into()));
        app.change_project(Change::Leave);
        app.open(file);
        app.doc.as_mut().unwrap().table.entries[0].description.value = "changed".into();
        app.change_project(Change::Create("Second".into()));
        assert!(app.doc.as_ref().unwrap().table.changed());
        let ctx = Context::default();
        manager(&mut app, &ctx);
        for button in ["Annulla", "Scarta modifiche"] {
            frame(&ctx, &mut app, vec![]);
            click(&ctx, &mut app, "First");
            assert!(matches!(
                app.pending,
                Some(Pending::Project(Change::Switch(1)))
            ));
            assert_eq!(app.settings.project_name(), Some("Second"));
            assert!(app.doc.as_ref().unwrap().table.changed());
            frame(&ctx, &mut app, vec![]);
            click(&ctx, &mut app, button);
            assert!(app.pending.is_none());
        }
        assert_eq!(app.settings.project_name(), Some("First"));
        assert!(app.doc.is_none());
    }

    #[test]
    fn project_settings_history_and_global_defaults_are_independent() {
        let temp = tempdir().unwrap();
        let dir = temp.path();
        let mut app = start(dir);
        let preset = Preset {
            kind: Kind::I16,
            unaligned: true,
            between: true,
            limit_mib: 94,
        };
        app.settings.remember(&dir.join("global.ct"));
        app.change_project(Change::Create("A".into()));
        app.scanner.load_preset(preset, "");
        app.scanner.hidden = true;
        let file = dir.join(std::ffi::OsStr::from_bytes(b"game\xff.CT"));
        fs::write(&file, EXAMPLE).unwrap();
        let project = &mut app.settings.projects.catalog.projects[0];
        project.link(&file).unwrap();
        project.link(&file).unwrap();
        app.open(file.clone());
        app.open(dir.join("missing.CT"));
        assert_eq!(app.settings.history(), std::slice::from_ref(&file));
        app.change_project(Change::Create("B".into()));
        assert!(app.settings.history().is_empty());
        assert!(app.scanner.preset() == Preset::default());
        assert!(!app.scanner.hidden);
        app.settings.remember(&dir.join("b.ct"));
        app.change_project(Change::Leave);
        assert_eq!(app.settings.history(), [dir.join("global.ct")]);
        assert_eq!(app.scanner.limit_mib, Some(512));
        let path = dir.join("projects.json");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let mut app = start(dir);
        assert!(!app.settings.projects.available(" a ", false));
        app.change_project(Change::Switch(1));
        assert!(app.scanner.preset() == preset);
        assert!(app.scanner.hidden);
        assert_eq!(app.settings.history(), std::slice::from_ref(&file));
        let ctx = Context::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "⚙");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Ricorda le tabelle recenti");
        click(&ctx, &mut app, "Fine");
        let mut app = start(dir);
        assert!(app.settings.history().is_empty());
        assert!(
            app.settings
                .projects
                .catalog
                .projects
                .iter()
                .all(|p| p.recent.is_empty())
        );
        assert_eq!(
            app.settings.projects.catalog.projects[0].tables,
            std::slice::from_ref(&file)
        );
        app.change_project(Change::Switch(0));
        app.change_project(Change::Delete);
        assert_eq!(fs::read_to_string(file).unwrap(), EXAMPLE);
        assert_eq!(start(dir).settings.projects.catalog.projects.len(), 1);
    }

    #[test]
    fn unreadable_or_future_catalog_is_preserved() {
        let temp = tempdir().unwrap();
        let path = temp.path().join("projects.json");
        for bad in [
            "{",
            r#"{"version":2,"projects":[]}"#,
            r#"{"version":1,"projects":[{"name":"a"},{"name":" A "}]}"#,
        ] {
            fs::write(&path, bad).unwrap();
            let mut app = start(temp.path());
            assert!(app.settings.projects.read_error.is_some());
            app.settings.projects.dirty = true;
            app.settings.remember(&temp.path().join("game.ct"));
            app.settings.flush();
            assert_eq!(fs::read_to_string(&path).unwrap(), bad);
        }
    }
}
