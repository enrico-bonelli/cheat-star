//! Desktop preferences and project settings share bounded, atomic JSON storage.
pub(crate) mod library;
pub(crate) mod projects;
use crate::{
    App, filename,
    i18n::{Language, tr},
    workspace::Workspace,
};
use anyhow::{Context as _, Result, ensure};
use eframe::egui::{self, Context, Ui, ViewportCommand, vec2};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

const RECENT_LIMIT: usize = 10;
const MAX_CONFIG: u64 = 256 * 1024;
const MIN_SIZE: [f32; 2] = [760., 480.];
const SIZE: [f32; 2] = [1110., 720.];

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Layout {
    size: [f32; 2],
    position: Option<[f32; 2]>,
    maximized: bool,
    panels: Workspace,
    hide_scanner: bool,
    show_monitor: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            size: SIZE,
            position: None,
            maximized: false,
            panels: Workspace::default(),
            hide_scanner: false,
            show_monitor: false,
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    language: Language,
    show_home: bool,
    remember_recent: bool,
    #[serde(with = "paths")]
    recent: Vec<PathBuf>,
    restore_layout: bool,
    layout: Layout,
    limit_mib: usize,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: Language::Italian,
            show_home: true,
            remember_recent: true,
            recent: Vec::new(),
            restore_layout: true,
            layout: Layout::default(),
            limit_mib: 512,
        }
    }
}

impl Preferences {
    fn read(path: &Path) -> Result<Self> {
        let mut prefs: Self = read_json(path, MAX_CONFIG)?;
        prefs.limit_mib = prefs.limit_mib.clamp(1, 4096);
        if !prefs.restore_layout {
            prefs.layout = Layout::default();
        }
        prefs.layout.panels.validate();
        for (size, min) in prefs.layout.size.iter_mut().zip(MIN_SIZE) {
            *size = size.clamp(min, 16384.);
        }
        sanitize_paths(
            &mut prefs.recent,
            if prefs.remember_recent {
                RECENT_LIMIT
            } else {
                0
            },
        );
        Ok(prefs)
    }

    fn write(&self, path: &Path) -> Result<()> {
        write_json(self, path, MAX_CONFIG)
    }
}

fn sanitize_paths(paths: &mut Vec<PathBuf>, limit: usize) {
    let mut valid = Vec::new();
    for path in std::mem::take(paths) {
        if valid.len() == limit {
            break;
        }
        if path.is_absolute() && !valid.contains(&path) {
            valid.push(path);
        }
    }
    *paths = valid;
}

fn read_json<T: serde::de::DeserializeOwned + Default>(path: &Path, limit: u64) -> Result<T> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        Err(e) => return Err(e.into()),
    };
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "Settings file too large");
    Ok(serde_json::from_slice(&bytes)?)
}

fn write_json(data: &impl Serialize, path: &Path, limit: u64) -> Result<()> {
    let dir = path.parent().context("Missing settings directory")?;
    fs::create_dir_all(dir)?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut tmp, data)?;
    tmp.write_all(b"\n")?;
    ensure!(
        tmp.as_file().metadata()?.len() <= limit,
        "Settings file too large"
    );
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

// Keep ordinary paths human-readable and preserve non-UTF-8 Linux filenames.
mod paths {
    use serde::{Deserialize, Deserializer, Serializer, ser::SerializeSeq};
    use std::{
        ffi::OsString,
        os::unix::ffi::{OsStrExt, OsStringExt},
        path::PathBuf,
    };
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Text(String),
        Bytes(Vec<u8>),
    }
    pub fn serialize<S: Serializer>(items: &[PathBuf], writer: S) -> Result<S::Ok, S::Error> {
        let mut seq = writer.serialize_seq(Some(items.len()))?;
        for path in items {
            match path.to_str() {
                Some(s) => seq.serialize_element(s)?,
                None => seq.serialize_element(path.as_os_str().as_bytes())?,
            }
        }
        seq.end()
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(reader: D) -> Result<Vec<PathBuf>, D::Error> {
        let items = Vec::<Stored>::deserialize(reader)?;
        Ok(items
            .into_iter()
            .map(|item| match item {
                Stored::Text(s) => PathBuf::from(s),
                Stored::Bytes(bytes) => PathBuf::from(OsString::from_vec(bytes)),
            })
            .collect())
    }
}

fn config_path(xdg: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    xdg.filter(|p| p.is_absolute())
        .or_else(|| home.filter(|p| p.is_absolute()).map(|p| p.join(".config")))
        .map(|p| p.join("cheat-star/settings.json"))
}

pub struct Settings {
    prefs: Preferences,
    projects: projects::Book,
    path: Option<PathBuf>,
    saved: Preferences,
    pending: Option<Instant>,
    pub open: bool,
    pub warning: Option<String>,
    place_window: bool,
}

// A detached instance is useful for embedded and headless UI sessions.
impl Default for Settings {
    fn default() -> Self {
        let prefs = Preferences {
            language: Language::English,
            ..Default::default()
        };
        Self {
            saved: prefs.clone(),
            prefs,
            projects: Default::default(),
            path: None,
            pending: None,
            open: false,
            warning: None,
            place_window: false,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let path = config_path(
            env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
            env::var_os("HOME").map(PathBuf::from),
        );
        Self::from_path(path)
    }

    fn from_path(path: Option<PathBuf>) -> Self {
        let result = path
            .as_deref()
            .context("Missing configuration directory")
            .and_then(Preferences::read);
        let (prefs, warning) = match result {
            Ok(prefs) => (prefs, None),
            Err(err) => (Preferences::default(), Some(err.to_string())),
        };
        let mut projects = projects::Book::load(path.as_deref(), prefs.remember_recent);
        if !prefs.restore_layout {
            projects.clear_layouts();
        }
        Self {
            saved: prefs.clone(),
            projects,
            prefs,
            path,
            warning,
            place_window: true,
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn test_language(&mut self, language: Language) {
        self.prefs.language = language;
    }

    pub fn language(&self) -> Language {
        self.prefs.language
    }

    pub fn viewport(&self) -> egui::ViewportBuilder {
        egui::ViewportBuilder::default()
            .with_min_inner_size(MIN_SIZE)
            .with_inner_size(self.prefs.layout.size)
            .with_maximized(self.prefs.layout.maximized)
    }

    pub fn remember(&mut self, path: &Path) {
        if !self.prefs.remember_recent {
            return;
        }
        let Ok(path) = std::path::absolute(path) else {
            return;
        };
        let recent = self.history_mut();
        recent.retain(|p| p != &path);
        recent.insert(0, path);
        recent.truncate(RECENT_LIMIT);
    }

    pub fn recent_menu(&mut self, ui: &mut Ui) -> Option<PathBuf> {
        let mut choose = None;
        ui.menu_button(tr("Recent"), |ui| {
            if self.history().is_empty() {
                ui.weak(tr("No recent tables"));
            }
            let mut forget = None;
            for (i, path) in self.history().iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui
                        .add_sized([260., 24.], egui::Button::new(filename(path)).truncate())
                        .on_hover_text(path.display().to_string())
                        .clicked()
                    {
                        choose = Some(path.clone());
                        ui.close();
                    }
                    if ui
                        .small_button("×")
                        .on_hover_text(tr("Remove from list"))
                        .clicked()
                    {
                        forget = Some(i);
                    }
                });
            }
            if let Some(i) = forget {
                self.history_mut().remove(i);
            }
            if !self.history().is_empty() && ui.button(tr("Clear recent tables")).clicked() {
                self.history_mut().clear();
                ui.close();
            }
            ui.separator();
            if ui
                .button(tr("Preferences"))
                .on_hover_text("Ctrl+,")
                .clicked()
            {
                self.open = true;
                ui.close();
            }
        });
        choose
    }

    pub fn flush(&mut self) {
        self.pending = None;
        self.projects.flush();
        if let Some(path) = &self.path
            && self.warning.is_none()
            && self.prefs != self.saved
        {
            match self.prefs.write(path) {
                Ok(()) => self.saved = self.prefs.clone(),
                Err(e) => self.warning = Some(e.to_string()),
            }
        }
    }

    fn autosave(&mut self, ctx: &Context) {
        if self.path.is_none()
            || (!self.projects.needs_save() && (self.prefs == self.saved || self.warning.is_some()))
        {
            self.pending = None;
            return;
        }
        let delay = Duration::from_millis(650);
        let elapsed = self.pending.get_or_insert_with(Instant::now).elapsed();
        if elapsed >= delay {
            self.flush();
        } else {
            ctx.request_repaint_after(delay - elapsed);
        }
    }
}

impl App {
    pub fn from_settings(settings: Settings) -> Self {
        let mut app = Self::default();
        let layout = &settings.prefs.layout;
        app.workspace = layout.panels;
        app.scanner.hidden = layout.hide_scanner;
        app.scanner.limit_mib = Some(settings.prefs.limit_mib);
        if layout.show_monitor {
            app.live.toggle();
        }
        app.home = settings
            .prefs
            .show_home
            .then(|| projects::Home::new(&settings.projects));
        app.settings = settings;
        app
    }

    pub fn settings_ui(&mut self, ctx: &Context) {
        let mut close = false;
        if self.settings.open && self.pending.is_none() {
            let settings = &mut self.settings;
            let response = egui::Modal::new("preferences".into()).show(ctx, |ui| {
                let prefs = &mut settings.prefs;
                ui.set_width(392.);
                ui.heading(tr("Preferences"));
                ui.horizontal(|ui| {
                    ui.label("Lingua / Language");
                    ui.selectable_value(&mut prefs.language, Language::Italian, "Italiano");
                    ui.selectable_value(&mut prefs.language, Language::English, "English");
                });
                ui.separator();
                ui.checkbox(&mut prefs.show_home, tr("Show start screen at launch"));
                if ui
                    .checkbox(
                        &mut prefs.restore_layout,
                        tr("Restore window and panel layout"),
                    )
                    .changed()
                    && !prefs.restore_layout
                {
                    settings.projects.clear_layouts();
                }
                if ui.button(tr("Reset layout")).clicked() {
                    self.workspace = Workspace::default();
                    self.scanner.hidden = false;
                    if !settings.projects.active() {
                        prefs.layout = Layout::default();
                    }
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
                    ctx.send_viewport_cmd(ViewportCommand::InnerSize(SIZE.into()));
                }
                ui.horizontal(|ui| {
                    ui.label(tr("Snapshot limit"));
                    ui.add(
                        egui::DragValue::new(self.scanner.limit_mib.get_or_insert(512))
                            .range(1..=4096)
                            .suffix(" MiB"),
                    );
                });
                ui.separator();
                if ui
                    .checkbox(&mut prefs.remember_recent, tr("Remember recent tables"))
                    .changed()
                    && !prefs.remember_recent
                {
                    prefs.recent.clear();
                    settings.projects.clear_history();
                }
                if ui
                    .add_enabled(
                        !settings.history().is_empty(),
                        egui::Button::new(tr("Clear recent tables")),
                    )
                    .clicked()
                {
                    settings.history_mut().clear();
                }
                ui.small(tr(
                    "Only file paths are remembered. Games and tables never reopen automatically.",
                ));
                ui.separator();
                if let Some(path) = &settings.path {
                    ui.add(
                        egui::Label::new(egui::RichText::new(path.display().to_string()).small())
                            .truncate(),
                    )
                    .on_hover_text(path.display().to_string());
                }
                close = crate::primary(ui, tr("Done")).clicked();
            });
            close |= response.should_close();
            if close {
                self.settings.open = false;
            }
        }
        self.capture_project();
        let prefs = &mut self.settings.prefs;
        if !self.settings.projects.active() {
            prefs.limit_mib = self.scanner.limit_mib.unwrap_or(512);
        }
        if prefs.restore_layout {
            let layout = &mut prefs.layout;
            if !self.settings.projects.active() {
                layout.panels = self.workspace;
                layout.show_monitor = self.live.open;
                layout.hide_scanner = self.scanner.hidden;
            }
            let mut move_to = None;
            ctx.input(|i| {
                let view = i.viewport();
                if view.minimized == Some(true) || view.fullscreen == Some(true) {
                    return;
                }
                layout.maximized = view.maximized.unwrap_or(layout.maximized);
                if layout.maximized {
                    return;
                }
                let size = i.viewport_rect().size();
                if size.x >= MIN_SIZE[0] && size.y >= MIN_SIZE[1] {
                    layout.size = size.into();
                }
                // Wayland normally leaves the window position to the compositor.
                if let Some(rect) = view.outer_rect {
                    if self.settings.place_window
                        && let Some([x, y]) = layout.position
                        && let Some(screen) = view.monitor_size
                    {
                        let max = (screen - rect.size().max(vec2(96., 64.))).max(egui::Vec2::ZERO);
                        move_to = Some(egui::pos2(x.clamp(0., max.x), y.clamp(0., max.y)));
                    } else {
                        layout.position = Some(rect.min.into());
                    }
                }
                self.settings.place_window = false;
            });
            if let Some(position) = move_to {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(position));
            }
        } else {
            prefs.layout = Layout::default();
        }
        if close {
            self.settings.flush();
        } else {
            self.settings.autosave(ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{click, frame, label};
    use std::os::unix::fs::PermissionsExt;
    use tempfile::tempdir;

    fn start(path: &Path) -> App {
        App::from_settings(Settings::from_path(Some(path.to_owned())))
    }

    #[test]
    fn config_location_and_invalid_files_are_safe() {
        let home = Some(PathBuf::from("/home/player"));
        assert_eq!(
            config_path(Some("/custom".into()), home.clone()).unwrap(),
            Path::new("/custom/cheat-star/settings.json")
        );
        assert_eq!(
            config_path(Some("relative".into()), home).unwrap(),
            Path::new("/home/player/.config/cheat-star/settings.json")
        );
        assert!(config_path(None, None).is_none());
        let dir = tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "{").unwrap();
        let app = start(&path);
        assert!(app.settings.warning.is_some());
        assert_eq!(app.scanner.limit_mib, Some(512));
        assert!(app.doc.is_none());
        fs::write(&path,r#"{"layout":{"size":[-1,0],"panels":{"fraction":5,"tools_width":-7}},"recent":["relative.CT","/tmp/demo.ct","/tmp/demo.ct"],"limit_mib":9000}"#).unwrap();
        let app = start(&path);
        assert!(app.settings.warning.is_none());
        assert_eq!(app.settings.prefs.layout.size, MIN_SIZE);
        assert_eq!(app.scanner.limit_mib, Some(4096));
        assert_eq!(app.settings.prefs.recent, [PathBuf::from("/tmp/demo.ct")]);
    }

    #[test]
    fn recent_tables_are_bounded_and_only_successful_opens_are_recorded() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config/settings.json");
        let mut app = start(&path);
        for n in 0..12 {
            let ct = dir.path().join(format!("{n}.ct"));
            fs::write(&ct, crate::EXAMPLE).unwrap();
            app.open(ct);
        }
        let newest = dir.path().join("5.ct");
        app.open(newest.clone());
        app.open(dir.path().join("missing.ct"));
        assert_eq!(app.settings.prefs.recent.len(), 10);
        assert_eq!(app.settings.prefs.recent[0], newest);
        assert!(app.error.is_some());
        app.settings.flush();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let fresh = start(&path);
        assert_eq!(fresh.settings.prefs.recent, app.settings.prefs.recent);
        assert!(fresh.doc.is_none() && fresh.scanner.session.is_none());
        let json = fs::read_to_string(&path).unwrap();
        assert!(!json.contains("demo") && !json.contains("Movement speed"));
    }

    #[test]
    fn italian_ui_switches_language_and_restores_layout() {
        let ctx = Context::default();
        crate::style(&ctx);
        let dir = tempdir().unwrap();
        let path = dir.path().join("config/settings.json");
        let mut app = start(&path);
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Area di lavoro");
        let out = frame(&ctx, &mut app, vec![]);
        for name in [
            "Recenti",
            "Apri",
            "Prima scansione",
            "Successiva",
            "Nuovo gruppo",
            "Aggiungi",
            "Sola lettura",
        ] {
            assert!(label(&out, name).is_some(), "missing {name}");
        }
        click(&ctx, &mut app, "Esplora l’esempio");
        let out = frame(&ctx, &mut app, vec![]);
        for name in [
            "Organizza",
            "Salva copia",
            "Dettagli",
            "Compatibilità",
            "Comprimi tutto",
            "Aggiungi",
        ] {
            assert!(label(&out, name).is_some(), "missing {name}");
        }
        crate::tests::shortcut(&ctx, &mut app, egui::Key::F, egui::Modifiers::COMMAND);
        let out = frame(&ctx, &mut app, vec![egui::Event::Text("demo".into())]);
        for text in ["1/2", "↑", "↓", "×"] {
            assert!(label(&out, text).is_some(), "missing {text}");
        }
        click(&ctx, &mut app, "↓");
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(2));
        click(&ctx, &mut app, "×");
        click(&ctx, &mut app, "Compatibilità");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Esterne 2");
        click(&ctx, &mut app, "#12  Movement speed");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Tipo e puntatore");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Annulla");
        assert_eq!(
            app.doc.as_ref().unwrap().table.to_xml().unwrap(),
            crate::EXAMPLE
        );
        click(&ctx, &mut app, "Scanner");
        app.scanner.limit_mib = Some(768);
        app.workspace = serde_json::from_str(r#"{"fraction":0.65,"tools_width":475}"#).unwrap();
        click(&ctx, &mut app, "⚙");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "English");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Done");
        let mut fresh = start(&path);
        assert!(fresh.scanner.hidden && fresh.workspace == app.workspace);
        assert_eq!(fresh.scanner.limit_mib, Some(768));
        assert_eq!(fresh.settings.prefs.layout.size, MIN_SIZE);
        let output = frame(&ctx, &mut fresh, vec![]);
        assert!(label(&output, "Open a table").is_some());
        click(&ctx, &mut fresh, "⚙");
        frame(&ctx, &mut fresh, vec![]);
        click(&ctx, &mut fresh, "Reset layout");
        click(&ctx, &mut fresh, "Done");
        assert!(!fresh.scanner.hidden && fresh.workspace == Workspace::default());
    }

    #[test]
    fn opening_recent_keeps_discard_prompt_and_history_can_be_disabled() {
        let ctx = Context::default();
        crate::style(&ctx);
        let dir = tempdir().unwrap();
        let path = dir.path().join("preferences.json");
        let mut app = start(&path);
        let file = dir.path().join("pròva.CT");
        fs::write(&file, crate::EXAMPLE).unwrap();
        app.open(file.clone());
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Nuova");
        click(&ctx, &mut app, "Organizza");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Nuovo gruppo");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Recenti");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "pròva.CT");
        frame(&ctx, &mut app, vec![]);
        assert!(app.pending.is_some());
        click(&ctx, &mut app, "Annulla");
        assert!(app.doc.as_ref().unwrap().table.changed());
        click(&ctx, &mut app, "Recenti");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "pròva.CT");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Scarta modifiche");
        assert_eq!(app.doc.as_ref().unwrap().path.as_ref(), Some(&file));
        click(&ctx, &mut app, "⚙");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Ricorda le tabelle recenti");
        click(&ctx, &mut app, "Fine");
        let mut fresh = start(&path);
        fresh.open(file);
        assert!(!fresh.settings.prefs.remember_recent);
        assert!(fresh.settings.prefs.recent.is_empty());
    }
    #[test]
    fn recent_copies_preserve_linux_paths_and_ignore_failed_saves() {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt};
        let dir = tempdir().unwrap();
        let config = dir.path().join("settings.json");
        let mut app = start(&config);
        let source = dir.path().join("first.CT");
        fs::write(&source, crate::EXAMPLE).unwrap();
        app.open(source.clone());
        let target = dir
            .path()
            .join(OsString::from_vec(vec![255, b'.', b'C', b'T']));
        app.save_to(target.clone());
        app.save_to(source.clone());
        assert!(app.error.is_some());
        app.settings.flush();
        assert_eq!(start(&config).settings.prefs.recent, [target, source]);
    }

    #[test]
    fn position_is_restored_within_the_screen_and_maximization_keeps_normal_size() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(
            &path,
            r#"{"layout":{"position":[2000,-10],"size":[990,670]}}"#,
        )
        .unwrap();
        let ctx = Context::default();
        let mut app = start(&path);
        let mut input = egui::RawInput::default();
        let size = vec2(990., 670.);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        input.screen_rect = Some(rect);
        let info = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        info.outer_rect = Some(rect);
        info.monitor_size = Some(vec2(1200., 900.));
        let mut out = ctx.run_ui(input.clone(), |ui| app.draw(ui));
        out.textures_delta.clear();
        let root = &out.viewport_output[&egui::ViewportId::ROOT];
        assert!(root.commands.iter().any(
            |cmd| matches!(cmd,ViewportCommand::OuterPosition(pos) if *pos==egui::pos2(210.,0.))
        ));
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            vec2(1200., 900.),
        ));
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .maximized = Some(true);
        ctx.run_ui(input, |ui| app.draw(ui)).textures_delta.clear();
        app.settings.flush();
        let saved = Preferences::read(&path).unwrap();
        assert_eq!(saved.layout.size, [990., 670.]);
        assert!(saved.layout.maximized);
    }

    #[test]
    fn shortcut_and_layout_opt_out_keep_defaults_after_restart() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("prefs.json");
        let mut app = start(&path);
        let ctx = Context::default();
        crate::style(&ctx);
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Area di lavoro");
        click(&ctx, &mut app, "Scanner");
        crate::tests::shortcut(&ctx, &mut app, egui::Key::Comma, egui::Modifiers::COMMAND);
        click(
            &ctx,
            &mut app,
            "Ricorda dimensioni e disposizione dei pannelli",
        );
        click(&ctx, &mut app, "Fine");
        let fresh = start(&path);
        assert!(app.scanner.hidden && !fresh.scanner.hidden);
        assert!(!fresh.settings.prefs.restore_layout);
        assert_eq!(fresh.settings.prefs.layout.size, SIZE);
    }
}
