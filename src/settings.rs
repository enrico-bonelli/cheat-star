//! Desktop preferences and project settings share bounded, atomic JSON storage.
pub(crate) mod library;
pub(crate) mod projects;
use crate::desktop::{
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
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            size: SIZE,
            position: None,
            maximized: false,
            panels: Workspace::default(),
            hide_scanner: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct LuaTimeout(u64);

impl Default for LuaTimeout {
    fn default() -> Self {
        Self(5)
    }
}

impl LuaTimeout {
    const RANGE: std::ops::RangeInclusive<u64> = 1..=60;

    pub(super) fn duration(self) -> Duration {
        Duration::from_secs(self.0)
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    /// Nothing chosen: follow the language of the system.
    ui_language: Option<Language>,
    /// Up to 0.9.0 every file named a language, chosen or not.
    #[serde(rename = "language", skip_serializing)]
    old_language: Option<Language>,
    show_home: bool,
    remember_recent: bool,
    #[serde(with = "paths")]
    recent: Vec<PathBuf>,
    restore_layout: bool,
    layout: Layout,
    limit_mib: usize,
    lua_timeout_secs: LuaTimeout,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            ui_language: None,
            old_language: None,
            show_home: true,
            remember_recent: true,
            recent: Vec::new(),
            restore_layout: true,
            layout: Layout::default(),
            limit_mib: 512,
            lua_timeout_secs: LuaTimeout::default(),
        }
    }
}

impl Preferences {
    fn read(path: &Path) -> Result<Self> {
        let mut prefs: Self = read_json(path, MAX_CONFIG)?;
        // Italian was the default, so only English was certainly a choice.
        if prefs.old_language.take() == Some(Language::English) {
            prefs.ui_language.get_or_insert(Language::English);
        }
        prefs.limit_mib = prefs.limit_mib.clamp(1, 4096);
        if !LuaTimeout::RANGE.contains(&prefs.lua_timeout_secs.0) {
            prefs.lua_timeout_secs = LuaTimeout::default();
        }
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

/// The language of the messages, by the usual rules of gettext. Anything
/// that is not Italian gets English.
fn system_language(var: impl Fn(&str) -> Option<String>) -> Language {
    let set = |name| var(name).filter(|value| !value.is_empty());
    let code = |locale: &str| {
        let end = locale.find(['_', '.', '@']).unwrap_or(locale.len());
        locale[..end].to_ascii_lowercase()
    };
    let locale = set("LC_ALL")
        .or_else(|| set("LC_MESSAGES"))
        .or_else(|| set("LANG"))
        .map_or_else(String::new, |value| code(&value));
    if matches!(locale.as_str(), "" | "c" | "posix") {
        return Language::English;
    }
    let preferred = set("LANGUAGE").and_then(|list| {
        list.split(':')
            .find_map(|entry| match code(entry).as_str() {
                "it" => Some(Language::Italian),
                "en" => Some(Language::English),
                _ => None,
            })
    });
    preferred.unwrap_or(if locale == "it" {
        Language::Italian
    } else {
        Language::English
    })
}

pub struct Settings {
    prefs: Preferences,
    system: Language,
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
        let prefs = Preferences::default();
        Self {
            system: Language::English,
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
        Self::from_path(path, system_language(|name| env::var(name).ok()))
    }

    fn from_path(path: Option<PathBuf>, system: Language) -> Self {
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
            system,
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
        self.prefs.ui_language = Some(language);
    }

    pub(super) fn lua_timeout(&self) -> LuaTimeout {
        self.prefs.lua_timeout_secs
    }

    pub fn language(&self) -> Language {
        self.prefs.ui_language.unwrap_or(self.system)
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
                    let chosen = &mut prefs.ui_language;
                    ui.selectable_value(chosen, None, tr("Automatic"))
                        .on_hover_text(tr("Use the language of the system"));
                    ui.selectable_value(chosen, Some(Language::English), "English");
                    ui.selectable_value(chosen, Some(Language::Italian), "Italiano");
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
                ui.horizontal(|ui| {
                    ui.label(tr("Lua timeout"));
                    ui.add(egui::DragValue::new(&mut prefs.lua_timeout_secs.0)
                        .range(LuaTimeout::RANGE).suffix(" s"))
                        .on_hover_text(tr("Applies to the next Lua command or timer pulse. Dialog waits are excluded."));
                    if ui.small_button(tr("Default")).clicked() {
                        prefs.lua_timeout_secs = LuaTimeout::default();
                    }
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
                close = crate::desktop::primary(ui, tr("Done")).clicked();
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
mod tests;
