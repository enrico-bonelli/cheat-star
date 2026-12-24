use crate::i18n::tr;
#[macro_use]
mod i18n;
mod live;
mod lua_batch;
mod memory;
mod organize;
mod report;
mod scanner;
mod settings;
mod value_editor;
mod watch;
mod workspace;
use live::Live;
use std::path::{Path, PathBuf};

use cheat_star::{Field, Record, Table, scan::Kind};
use eframe::egui::{
    self, Align, Align2, Button, Color32, Context, FontId, Frame, Key, Layout, Modifiers, Panel,
    RichText, ScrollArea, Sense, TextEdit, Ui, ViewportCommand, vec2,
};

const EXAMPLE: &str = include_str!("../examples/tour.CT");
const ACCENT: Color32 = Color32::from_rgb(93, 224, 192);
const MUTED: Color32 = Color32::from_rgb(152, 167, 187);
const SURFACE: Color32 = Color32::from_rgb(26, 33, 45);
const INK: Color32 = Color32::from_rgb(17, 23, 33);
const TEXT: Color32 = Color32::from_rgb(229, 236, 245);

fn write_json(value: &impl serde::Serialize) {
    let mut out = std::io::stdout().lock();
    if let Err(err) = serde_json::to_writer_pretty(&mut out, value) {
        eprintln!("{err}");
        std::process::exit(1);
    }
    use std::io::Write;
    if writeln!(out).is_err() {
        std::process::exit(1);
    }
}

fn main() -> eframe::Result {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    let usage = "Usage: cheat-star [TABLE.CT] | --check-table TABLE.CT | --check-aa TABLE.CT [--memory IMAGE.json] | --check-mixed TABLE.CT [--local-data] | --check-hotkeys TABLE.CT | --check-lua TABLE.CT | --audit-lua TABLE.CT... | --run-lua TABLE.CT [ID[@ENTRY]] [--memory IMAGE.json [--simulate-writes]] [--allow-record ID[@ENTRY]]... [--local-data ID[@ENTRY]]... [--allow-hotkey ID[@ENTRY]]... [--advance-ms N] [--responses INPUT.json] | --compare-tables BEFORE.CT AFTER.CT | --version | --help";
    let path = match first.as_deref().and_then(|arg| arg.to_str()) {
        Some("--version" | "-V") if args.len() == 0 => {
            println!("Cheat Star {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some("--help" | "-h") if args.len() == 0 => {
            println!("{usage}");
            return Ok(());
        }
        Some("--check-aa") if matches!(args.len(), 1 | 3) => {
            let path = PathBuf::from(args.next().unwrap());
            let image = match args.next() {
                None => None,
                Some(flag) if flag == "--memory" => Some(PathBuf::from(args.next().unwrap())),
                _ => {
                    eprintln!("{usage}");
                    std::process::exit(2);
                }
            };
            let check = Table::open(&path)
                .and_then(|t| match image {
                    None => t.check_aa(),
                    Some(file) => {
                        use anyhow::Context;
                        let memory = cheat_star::scan::MemoryImage::open(&file)
                            .with_context(|| file.display().to_string())?;
                        t.check_aa_with_image(&memory)
                    }
                })
                .unwrap_or_else(|e| {
                    eprintln!("{}: {e:#}", path.display());
                    std::process::exit(1);
                });
            write_json(&check);
            if check.errors > 0 || check.verification.failed() {
                std::process::exit(1);
            }
            return Ok(());
        }
        Some("--check-mixed") if matches!(args.len(), 1 | 2) => {
            let path = PathBuf::from(args.next().unwrap());
            let local = match args.next() {
                None => false,
                Some(flag) if flag == "--local-data" => true,
                _ => {
                    eprintln!("{usage}");
                    std::process::exit(2);
                }
            };
            let check = Table::open(&path)
                .and_then(|t| {
                    if local {
                        t.check_mixed_with_local_data()
                    } else {
                        t.check_mixed()
                    }
                })
                .unwrap_or_else(|e| {
                    eprintln!("{}: {e:#}", path.display());
                    std::process::exit(1)
                });
            write_json(&check);
            return Ok(());
        }
        Some("--check-hotkeys") if args.len() == 1 => {
            let path = PathBuf::from(args.next().unwrap());
            let check = Table::open(&path)
                .and_then(|t| t.check_hotkeys())
                .unwrap_or_else(|e| {
                    eprintln!("{}: {e:#}", path.display());
                    std::process::exit(1)
                });
            write_json(&check);
            return Ok(());
        }
        Some("--check-lua") if args.len() == 1 => {
            let path = PathBuf::from(args.next().unwrap());
            let check = Table::open(&path)
                .and_then(|t| t.check_lua())
                .unwrap_or_else(|e| {
                    eprintln!("{}: {e:#}", path.display());
                    std::process::exit(1);
                });
            write_json(&check);
            if !check.errors.is_empty() {
                std::process::exit(1);
            }
            return Ok(());
        }
        Some("--audit-lua") if args.len() > 1 => {
            let report = lua_batch::audit(args.map(PathBuf::from)).unwrap_or_else(|e| {
                eprintln!("{e:#}");
                std::process::exit(1)
            });
            write_json(&report);
            if report.errors > 0 {
                std::process::exit(1)
            }
            return Ok(());
        }
        Some("--audit-lua") if args.len() == 1 => {
            let path = PathBuf::from(args.next().unwrap());
            let check = Table::open(&path)
                .and_then(|t| t.audit_lua())
                .unwrap_or_else(|e| {
                    eprintln!("{}: {e:#}", path.display());
                    std::process::exit(1);
                });
            write_json(&check);
            if !check.syntax.errors.is_empty() {
                std::process::exit(1);
            }
            return Ok(());
        }
        Some("--run-lua") if args.len() > 0 => {
            let path = PathBuf::from(args.next().unwrap());
            let mut args = args.peekable();
            let parse_id = |arg: std::ffi::OsString| {
                arg.to_str()
                    .and_then(|s| s.parse::<cheat_star::lua::RecordSelector>().ok())
                    .unwrap_or_else(|| {
                        eprintln!("Expected a decimal record ID or ID@ENTRY");
                        std::process::exit(2);
                    })
            };
            let id = args
                .next_if(|v| {
                    v != "--memory"
                        && v != "--allow-record"
                        && v != "--local-data"
                        && v != "--allow-hotkey"
                        && v != "--advance-ms"
                        && v != "--simulate-writes"
                        && v != "--responses"
                })
                .map(parse_id);
            let mut allowed = Vec::new();
            let mut hotkeys = Vec::new();
            let mut advance = None;
            let mut memory = None;
            let mut simulate = false;
            let mut local_data = Vec::new();
            let mut responses = None;
            while let Some(flag) = args.next() {
                if flag == "--simulate-writes" && !simulate {
                    simulate = true;
                    continue;
                }
                match args.next() {
                    Some(value) if flag == "--advance-ms" && advance.is_none() => {
                        advance = Some(
                            value
                                .to_str()
                                .and_then(|v| v.parse::<u32>().ok())
                                .unwrap_or_else(|| {
                                    eprintln!("Expected a nonnegative millisecond count");
                                    std::process::exit(2);
                                }),
                        );
                    }
                    Some(file) if flag == "--responses" && responses.is_none() => {
                        responses = Some(PathBuf::from(file))
                    }
                    Some(file) if flag == "--memory" && memory.is_none() => {
                        memory = Some(PathBuf::from(file))
                    }
                    Some(value) if flag == "--allow-hotkey" && hotkeys.len() < 32 => {
                        hotkeys.push(parse_id(value))
                    }
                    Some(value) if flag == "--local-data" && local_data.len() < 32 => {
                        local_data.push(parse_id(value))
                    }
                    Some(value) if flag == "--allow-record" && allowed.len() < 32 => {
                        allowed.push(parse_id(value))
                    }
                    _ => {
                        eprintln!("{usage}");
                        std::process::exit(2);
                    }
                }
            }
            if !allowed.is_empty() && id.is_none() && hotkeys.is_empty() {
                eprintln!("--allow-record requires a root or --allow-hotkey");
                std::process::exit(2);
            }
            if !local_data.is_empty() && (memory.is_some() || simulate) {
                eprintln!("--local-data cannot be combined with --memory or --simulate-writes");
                std::process::exit(2);
            }
            if simulate && memory.is_none() {
                eprintln!("--simulate-writes requires --memory IMAGE.json");
                std::process::exit(2);
            }
            let responses = responses.map(|file| {
                cheat_star::lua::Responses::open(&file).unwrap_or_else(|e| {
                    eprintln!("{}: {e:#}", file.display());
                    std::process::exit(1);
                })
            });
            let image = memory.map(|file| {
                cheat_star::scan::MemoryImage::open(&file).unwrap_or_else(|e| {
                    eprintln!("{}: {e:#}", file.display());
                    std::process::exit(1);
                })
            });
            let table = Table::open(&path).unwrap_or_else(|e| {
                eprintln!("{}: {e:#}", path.display());
                std::process::exit(1);
            });
            // The instruction hook cannot interrupt a long native library call.
            // Keep a wall-clock deadline in this standalone command only.
            let (done, wait) = std::sync::mpsc::channel::<()>();
            std::thread::spawn(move || {
                if matches!(
                    wait.recv_timeout(std::time::Duration::from_secs(5)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) {
                    eprintln!("Lua wall time limit exceeded");
                    std::process::exit(1);
                }
            });
            let result = table.run_lua_with_local_data(
                cheat_star::lua::Session {
                    id,
                    image: image.as_ref(),
                    allowed: &allowed,
                    hotkeys: &hotkeys,
                    advance_ms: advance.unwrap_or(0),
                    simulate,
                    responses: responses.as_ref(),
                },
                &local_data,
            );
            drop(done);
            match result {
                Ok(run) => write_json(&run),
                Err(e) => {
                    eprintln!("{}: {e:#}", path.display());
                    std::process::exit(1);
                }
            }
            return Ok(());
        }
        Some("--compare-tables") if args.len() == 2 => {
            let before = PathBuf::from(args.next().unwrap());
            let after = PathBuf::from(args.next().unwrap());
            let report =
                cheat_star::compare::Comparison::open(&before, &after).unwrap_or_else(|err| {
                    eprintln!("{err:#}");
                    std::process::exit(1);
                });
            write_json(&report);
            return Ok(());
        }
        Some("--check-table") if args.len() == 1 => {
            let path = PathBuf::from(args.next().unwrap());
            let table = Table::open(&path).unwrap_or_else(|err| {
                eprintln!("{}: {err:#}", path.display());
                std::process::exit(1);
            });
            let report = table.compatibility();
            println!("Entries: {}", table.entries.len());
            for status in cheat_star::compat::Status::ALL {
                println!("{}: {}", status.label(), report.count(status));
            }
            println!(
                "AA scripts with Lua: {}",
                report.scripts.values().filter(|s| s.lua).count()
            );
            println!(
                "AA declared names: {}",
                report
                    .symbols
                    .iter()
                    .filter(|s| !s.providers.is_empty())
                    .count()
            );
            println!(
                "AA possible dependent entries: {}",
                report.script_dependents()
            );
            println!(
                "AA names with multiple scripts: {}",
                report
                    .symbols
                    .iter()
                    .filter(|s| s.providers.len() > 1)
                    .count()
            );
            println!(
                "AA partial indexes: {}",
                report.scripts.values().filter(|s| s.partial).count()
            );
            println!("Lua literal calls: {}", report.lua.calls.len());
            println!("Lua skipped arguments: {}", report.lua.skipped);
            println!("Lua partial index: {}", report.lua.partial);
            println!("Graph targets: {}", report.graph.len());
            println!(
                "Graph ambiguous targets: {}",
                report
                    .graph
                    .iter()
                    .filter(|(k, links)| links.ambiguous(k))
                    .count()
            );
            return Ok(());
        }
        Some("--") if args.len() == 1 => args.next().map(PathBuf::from),
        arg if args.len() != 0 || arg.is_some_and(|s| s.starts_with('-')) => {
            eprintln!("{usage}");
            std::process::exit(2);
        }
        _ => first.map(PathBuf::from),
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
                app.open(path);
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
}

impl App {
    fn transfer(&mut self, records: Vec<Record>) -> bool {
        let doc = self
            .doc
            .get_or_insert_with(|| Editor::new(Table::empty(), None));
        doc.watches.bind(self.scanner.session.as_ref());
        if records.is_empty() {
            return true;
        }
        self.error = doc.append(records).err().map(|err| err.to_string());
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

    fn save(&mut self) {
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
                self.settings.remember(&path);
                doc.path = Some(path);
                doc.table = table;
                doc.organization = Default::default();
                doc.watches.revalidate(&doc.table);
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

    fn draw_localized(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if !self.closing
            && ctx.input(|i| i.viewport().close_requested())
            && self.doc.as_ref().is_some_and(|d| d.table.changed())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.pending = Some(Pending::Close);
        }
        let active = !self.settings.open
            && self.project_dialog.is_none()
            && self.library.is_none()
            && self.pending.is_none()
            && self.draft.is_none()
            && self
                .doc
                .as_ref()
                .is_none_or(|doc| doc.dialog.is_none() && doc.report.is_none());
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
            self.scanner.viewer.open();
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
                    });
                });
        }
        if active {
            let dropped = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned()));
            if let Some(path) = recent
                .or(dropped)
                .or_else(|| open.then(|| picker().pick_file()).flatten())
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
                        ui.colored_label(Color32::LIGHT_RED, crate::i18n::diagnostic(message));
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

        self.scanner.poll(ui);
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
                doc.watches.tick(&panes.table.list);
                if active {
                    doc.organization.shortcuts(&ctx);
                }
                doc.draw(&mut panes.table, find, &self.live, active);
                if let Some(command) = doc.organization.pending.take() {
                    if let Err(err) = doc.execute_command(command) {
                        self.error = Some(err.to_string());
                    }
                    ctx.request_repaint();
                }
                if let Some((at, kind)) = doc.browse.take() {
                    self.scanner.viewer.browse(at, kind);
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
                            self.error = Some(err.to_string());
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
            && self
                .doc
                .as_ref()
                .is_none_or(|doc| doc.dialog.is_none() && doc.report.is_none())
            && let Some(session) = self.scanner.session.as_deref()
            && let Some(record) = self.scanner.viewer.draw(&ctx, session)
        {
            self.transfer(vec![record]);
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
        }
        self.settings_ui(&ctx);
        self.project_ui(&ctx);
        self.library_ui(&ctx);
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

struct Columns {
    address: f32,
    kind: f32,
    value: f32,
}
impl Columns {
    fn new(r: egui::Rect) -> Self {
        let value = r.right() - (r.width() * 0.19).clamp(75., 190.);
        let kind = value - (r.width() * 0.145).clamp(57., 118.);
        let address = kind - (r.width() * 0.24).clamp(92., 220.);
        Self {
            address,
            kind,
            value,
        }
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
    selected: Option<usize>,
    show_lua: bool,
    watches: watch::Watches,
    add_requested: bool,
    browse: Option<(u64, Kind)>,
    reveal_added: bool,
}

impl Editor {
    fn new(table: Table, path: Option<PathBuf>) -> Self {
        let count = table.entries.len();
        Self {
            table,
            path,
            query: String::new(),
            collapsed: vec![false; count],
            selected: (count > 0).then_some(0),
            dialog: None,
            report: None,
            organization: Default::default(),
            show_lua: false,
            watches: watch::Watches::default(),
            add_requested: false,
            browse: None,
            reveal_added: false,
            rename: false,
        }
    }

    fn append(&mut self, records: Vec<Record>) -> anyhow::Result<()> {
        let before = self.snapshot();
        let start = self.table.append(records)?;
        self.organization.remember(before, None);
        self.organization.reset_selection();
        self.collapsed.resize(self.table.entries.len(), false);
        self.selected = Some(start);
        self.organization
            .extra
            .extend(start + 1..self.table.entries.len());
        self.query.clear();
        self.show_lua = false;
        self.reveal_added = true;
        for i in start..self.table.entries.len() {
            if let Ok(addr) = self.table.watch(i) {
                self.watches.add(i, addr);
            }
        }
        Ok(())
    }

    fn draw(&mut self, panes: &mut workspace::Row, find: bool, live: &Live, active: bool) {
        let ui = &mut panes.tools;
        if active
            && self.dialog.is_none()
            && self.report.is_none()
            && self.selected.is_some()
            && ui
                .ctx()
                .input_mut(|i| i.consume_key(Modifiers::NONE, Key::F2))
        {
            self.rename = true;
            self.show_lua = false;
        }
        ui.horizontal(|ui| {
            ui.heading(tr("Inspector"));
            if self.table.lua.is_some() {
                ui.selectable_value(&mut self.show_lua, false, tr("Entry"));
                ui.selectable_value(&mut self.show_lua, true, tr("Table Lua"));
            }
        });
        ui.separator();
        ScrollArea::vertical()
            .id_salt(("inspector", self.selected, self.show_lua))
            .auto_shrink([false, false])
            .show(ui, |ui| self.inspect(ui, live));

        let ui = &mut panes.list;
        let rows = self.table_toolbar(ui, find);
        if self
            .selected
            .is_some_and(|i| rows.binary_search(&i).is_err())
        {
            self.selected = rows.first().copied();
            self.organization.reset_selection();
        }
        self.organization
            .extra
            .retain(|i| rows.binary_search(i).is_ok());
        if active
            && self.dialog.is_none()
            && self.report.is_none()
            && !ui.ctx().text_edit_focused()
            && ui
                .ctx()
                .input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A))
        {
            self.selected = rows.first().copied();
            self.organization.reset_selection();
            self.organization.extra.extend(rows.iter().skip(1).copied());
        }
        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.), Sense::hover());
        let columns = Columns::new(header);
        let painter = ui.painter();
        for (x, name) in [
            (header.left() + 8., tr("Description")),
            (columns.address, tr("Address")),
            (columns.kind, tr("Type")),
            (columns.value, tr("Value")),
        ] {
            painter.text(
                egui::pos2(x, header.center().y),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(12.),
                MUTED,
            );
        }
        painter.hline(header.x_range(), header.bottom(), (1., SURFACE));
        if rows.is_empty() {
            ui.weak(if self.query.is_empty() {
                tr("Add scan results or enter an address.")
            } else {
                tr("No matching entries.")
            });
        }
        let mut area = ScrollArea::vertical()
            .id_salt("table-rows")
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.reveal_added)
            && let Some(index) = self.selected
            && let Ok(pos) = rows.binary_search(&index)
        {
            area = area.vertical_scroll_offset(pos as f32 * (28. + ui.spacing().item_spacing.y));
        }
        area.show_rows(ui, 28., rows.len(), |ui, range| {
            for &index in &rows[range] {
                self.row(ui, index, live, &rows);
            }
        });
    }

    fn table_toolbar(&mut self, ui: &mut Ui, find: bool) -> Vec<usize> {
        ui.horizontal(|ui| {
            self.organization.menu(ui, &self.table, self.selected);
            let id = ui.make_persistent_id("table-filter");
            let focused = ui.memory(|m| m.has_focus(id));
            let key = |mods, key| focused && ui.input_mut(|i| i.consume_key(mods, key));
            let backward = key(Modifiers::SHIFT, Key::Enter);
            let forward = !backward && key(Modifiers::NONE, Key::Enter);
            let search = ui
                .add(
                    TextEdit::singleline(&mut self.query)
                        .id(id)
                        .desired_width((ui.available_width() - 208.).clamp(72., 350.))
                        .hint_text(tr("Find   Ctrl+F")),
                )
                .on_hover_text(tr("Find entries · Ctrl+F"));
            if find {
                focus_text(&search, &self.query);
            }
            if search.changed() {
                self.organization.reset_selection();
                if self.query.is_empty() {
                    self.reveal_selection();
                }
            }
            let mut rows = None;
            if !self.query.is_empty() {
                let (visible, matches) = if self.query.trim().is_empty() {
                    (self.table.visible("", &self.collapsed), Vec::new())
                } else {
                    self.table.search(&self.query)
                };
                if search.changed() && !self.query.trim().is_empty() {
                    self.selected = matches.first().copied();
                    self.show_lua = false;
                    self.reveal_added = true;
                }
                let n = matches.len();
                let current = self.selected.and_then(|i| matches.binary_search(&i).ok());
                ui.spacing_mut().item_spacing.x = 3.;
                ui.spacing_mut().button_padding.x = 5.;
                ui.colored_label(
                    if n > 0 { ACCENT } else { MUTED },
                    format!("{}/{n}", current.map_or(0, |i| i + 1)),
                );
                let prev = ui
                    .add_enabled(n > 0, Button::new("↑"))
                    .on_hover_text(tr("Previous match · Shift+Enter"))
                    .clicked();
                let next = ui
                    .add_enabled(n > 0, Button::new("↓"))
                    .on_hover_text(tr("Next match · Enter"))
                    .clicked();
                if n > 0 && (prev || next || backward || forward) {
                    let i = self.selected.unwrap_or(0);
                    let pos = if prev || backward {
                        (matches.partition_point(|&row| row < i) + n - 1) % n
                    } else {
                        matches.partition_point(|&row| row <= i) % n
                    };
                    self.selected = Some(matches[pos]);
                    self.organization.reset_selection();
                    self.show_lua = false;
                    self.reveal_added = true;
                    search.request_focus();
                }
                if ui
                    .button("×")
                    .on_hover_text(tr("Clear filter · Esc"))
                    .clicked()
                    || (search.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)))
                {
                    search.surrender_focus();
                    self.organization.reset_selection();
                    if self.selected.is_none() && !self.table.entries.is_empty() {
                        self.selected = Some(0);
                    }
                    self.reveal_selection();
                } else {
                    rows = Some(visible);
                }
            } else {
                let expand = self.collapsed.iter().any(|b| *b);
                if ui
                    .button(if expand {
                        tr("Expand all")
                    } else {
                        tr("Collapse all")
                    })
                    .clicked()
                {
                    self.organization.reset_selection();
                    self.collapsed.fill(!expand);
                    if !expand {
                        while let Some(parent) =
                            self.selected.and_then(|i| self.table.entries[i].parent)
                        {
                            self.selected = Some(parent);
                        }
                    }
                }
            }
            let add = tr("Add address");
            let compact = !self.query.is_empty() && ui.available_width() < 100.;
            self.add_requested |= ui
                .button(if compact { "+" } else { add })
                .on_hover_text(add)
                .clicked();
            rows.unwrap_or_else(|| self.table.visible("", &self.collapsed))
        })
        .inner
    }

    fn row(&mut self, ui: &mut Ui, index: usize, live: &Live, visible: &[usize]) {
        let entry = &self.table.entries[index];
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::click());
        let columns = Columns::new(rect);
        let selected = self.selected == Some(index) || self.organization.extra.contains(&index);
        let painter = ui.painter_at(rect);
        if selected || response.hovered() {
            painter.rect_filled(
                rect,
                4.,
                if self.selected == Some(index) {
                    Color32::from_rgb(32, 76, 80)
                } else if selected {
                    Color32::from_rgb(29, 55, 62)
                } else {
                    SURFACE
                },
            );
        }
        if selected {
            painter.rect_filled(rect.with_max_x(rect.left() + 3.), 1., ACCENT);
        }
        let group = entry.end > index + 1;
        let x = rect.left() + 10. + (entry.depth.min(5) as f32) * 11.;
        let y = rect.center().y;
        if group {
            let folded = self.query.is_empty() && self.collapsed[index];
            let arrow = if folded {
                [(-2., -4.), (2., 0.), (-2., 4.)]
            } else {
                [(-4., -2.), (0., 2.), (4., -2.)]
            };
            painter.add(egui::Shape::line(
                arrow
                    .into_iter()
                    .map(|(dx, dy)| egui::pos2(x + dx, y + dy))
                    .collect(),
                (1.7, ACCENT),
            ));
        }
        let name = if entry.description.value.is_empty() {
            tr("(unnamed)")
        } else {
            entry.description.value.as_str()
        };
        let title = if entry.changed() || self.table.is_new(index) {
            format!("• {name}")
        } else {
            name.to_owned()
        };
        let profile = live
            .resource(entry)
            .filter(|_| !self.watches.contains(index));
        let current = self
            .watches
            .value(index)
            .map(|s| s.replace(['\r', '\n'], " "))
            .or_else(|| profile.map(|(v, _)| v.to_string()));
        let kind = if entry.script.is_some() {
            "Script"
        } else {
            entry.custom_type.as_ref().unwrap_or(&entry.kind)
        };
        let address = &entry.address.value;
        let draw = |left: f32, right: f32, text: &str, font: FontId, color: Color32| {
            let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
            job.wrap = egui::text::TextWrapping::truncate_at_width((right - left - 5.).max(1.));
            let galley = painter.layout_job(job);
            painter.galley(egui::pos2(left, y - galley.size().y / 2.), galley, color);
        };
        draw(
            x + 11.,
            columns.address,
            &title,
            FontId::proportional(13.),
            if group { ACCENT } else { TEXT },
        );
        draw(
            columns.address,
            columns.kind,
            address,
            FontId::monospace(12.),
            MUTED,
        );
        draw(
            columns.kind,
            columns.value,
            kind,
            FontId::proportional(12.),
            MUTED,
        );
        draw(
            columns.value,
            rect.right(),
            current
                .as_deref()
                .or_else(|| self.watches.status_text(index))
                .unwrap_or("—"),
            FontId::monospace(12.),
            if current.is_some() { ACCENT } else { MUTED },
        );

        if response.clicked() || response.secondary_clicked() {
            if group
                && self.query.is_empty()
                && (response.double_clicked()
                    || response.clicked()
                        && response
                            .interact_pointer_pos()
                            .is_some_and(|p| p.x < x + 12.))
            {
                self.collapsed[index] = !self.collapsed[index];
            } else if !group && response.double_clicked() {
                self.rename = true;
            }
            self.organization.click(
                &mut self.selected,
                index,
                visible,
                ui.input(|i| i.modifiers),
                response.secondary_clicked(),
            );
            self.show_lua = false;
        }
        response.context_menu(|ui| {
            if let Some(target) = self.watches.memory_target(&self.table, index, live)
                && ui.button(tr("Browse memory")).clicked()
            {
                self.browse = Some(target);
                ui.close();
            }
            if entry.description.editable() && ui.button(tr("Rename")).clicked() {
                self.rename = true;
                ui.close();
            }
            if !address.is_empty() && ui.button(tr("Copy address")).clicked() {
                ui.ctx().copy_text(address.clone());
                ui.close();
            }
            if let Some(value) = &current
                && ui.button(tr("Copy value")).clicked()
            {
                ui.ctx().copy_text(value.clone());
                ui.close();
            }
            let resolved = self
                .watches
                .reading(index)
                .map(|r| r.location)
                .or_else(|| profile.map(|(_, at)| at));
            if let Some(at) = resolved
                && ui.button(tr("Copy resolved address")).clicked()
            {
                ui.ctx().copy_text(format!("{at:X}"));
                ui.close();
            }
            if profile.is_none()
                && let Ok(addr) = self.table.watch(index)
            {
                self.watches.menu(ui, index, addr);
            }
            ui.separator();
            self.organization.actions(ui, &self.table, self.selected);
        });
        response.on_hover_ui(|ui| {
            ui.strong(name);
            if !address.is_empty() {
                ui.monospace(address);
            }
            if let Some(value) = current {
                ui.label(value);
            }
        });
    }

    fn inspect(&mut self, ui: &mut Ui, live: &Live) {
        if self.show_lua {
            if let Some(lua) = &self.table.lua {
                preview(ui, lua);
            }
            return;
        }
        let Some(i) = self.selected else {
            ui.weak(tr("No entry selected."));
            return;
        };
        let added = self.table.is_new(i);
        let entry = &self.table.entries[i];
        let remove = ui
            .horizontal_wrapped(|ui| {
                let name = entry.custom_type.as_ref().unwrap_or(&entry.kind);
                ui.colored_label(MUTED, format!("ID {}    •    {name}", entry.id));
                if entry.can_configure()
                    && self.organization.extra.is_empty()
                    && ui
                        .button(tr("Edit type & pointer"))
                        .on_hover_text("Ctrl+E")
                        .clicked()
                {
                    self.organization.pending = Some(organize::Command::Edit);
                }
                added && entry.end == i + 1 && ui.button(tr("Remove new entry")).clicked()
            })
            .inner;
        if remove {
            let before = self.snapshot();
            let keys: Vec<_> = self
                .table
                .entries
                .iter()
                .map(cheat_star::Entry::key)
                .collect();
            let removed = self.table.discard_new(i);
            self.organization.remember(before, removed);
            self.organization.reset_selection();
            self.watches.remap(&keys, &self.table);
            self.collapsed.remove(i);
            self.selected = self
                .table
                .entries
                .len()
                .checked_sub(1)
                .map(|last| last.min(i));
            return;
        }
        let entry = &mut self.table.entries[i];
        let before = (entry.description.value.clone(), entry.address.value.clone());
        let desc = field(ui, tr("Description"), &mut entry.description);
        if std::mem::take(&mut self.rename) && entry.description.editable() {
            desc.request_focus();
            if let Some(mut state) = TextEdit::load_state(ui.ctx(), desc.id) {
                let all = egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(entry.description.value.chars().count()),
                );
                state.cursor.set_char_range(Some(all));
                state.store(ui.ctx(), desc.id);
            }
            desc.scroll_to_me(None);
        }
        let mut focus = desc.has_focus().then_some(desc.id);
        if entry.address.editable() || !entry.address.value.is_empty() {
            let field = field(ui, tr("Address"), &mut entry.address);
            if field.has_focus() {
                focus = Some(field.id);
            }
        }
        if !entry.offsets.is_empty() {
            ui.label(tr("Offsets in table order"));
            ui.monospace(entry.offsets.join("  >  "));
        }
        let reverted = entry.changed() && ui.button(tr("Revert entry")).clicked();
        let changed_address = before.1 != entry.address.value;
        let edited = changed_address || before.0 != entry.description.value;
        self.organization.fields(i, before, focus, edited);
        if reverted {
            self.organization.remember_value(i, entry.clone());
            entry.revert();
        }
        if entry.kind == "Group" && entry.address.value.is_empty() {
            ui.colored_label(
                MUTED,
                localized_format!("{} nested entries", "{} voci annidate", entry.end - i - 1),
            );
            return;
        }
        let has_address = !entry.address.value.trim().is_empty() && entry.script.is_none();
        if changed_address || reverted {
            self.watches.remove(i);
            self.watches.revalidate(&self.table);
        }
        let target = self.watches.memory_target(&self.table, i, live);
        if let Some((value, at)) = live.resource(&self.table.entries[i])
            && !self.watches.contains(i)
        {
            ui.colored_label(
                ACCENT,
                localized_format!("Live value    {value}", "Valore attuale    {value}"),
            );
            watch::resolved_address(ui, at);
            if target.is_some() && ui.button(tr("Browse memory")).clicked() {
                self.browse = target;
            }
            return;
        }
        match self.table.watch(i) {
            Ok(address) => {
                if let Some(note) = address.display_note() {
                    ui.label(format!("{} · {}", tr(address.kind.name()), tr(note)));
                } else if address.kind.text() {
                    ui.small(localized_format!(
                        "{} · {} bytes",
                        "{} · {} byte",
                        tr(address.kind.name()),
                        address.bytes
                    ));
                } else {
                    ui.small(tr(address.kind.name()));
                }
                if self.report.is_none() {
                    self.watches.controls(ui, i, address);
                }
                if target.is_some() && ui.button(tr("Browse memory")).clicked() {
                    self.browse = target;
                }
            }
            Err(err) if added && self.table.entries[i].can_configure() => {
                let err = i18n::diagnostic(&err.to_string());
                ui.colored_label(
                    Color32::LIGHT_RED,
                    localized_format!("Check address · {err}", "Verifica indirizzo · {err}"),
                );
            }
            Err(err) if has_address => {
                let err = i18n::diagnostic(&err.to_string());
                ui.colored_label(
                    MUTED,
                    localized_format!(
                        "Watch unavailable · {err}",
                        "Monitoraggio non disponibile · {err}"
                    ),
                );
            }
            _ => {}
        }
        let entry = &self.table.entries[i];
        if let Some(script) = &entry.script {
            ui.separator();
            ui.strong("Auto Assembler");
            preview(ui, script);
        }
    }
}

fn field(ui: &mut Ui, label: &str, field: &mut Field) -> egui::Response {
    ui.add_space(6.);
    ui.horizontal(|ui| {
        ui.add_sized([74., 24.], egui::Label::new(label));
        ui.add_enabled(
            field.editable(),
            TextEdit::singleline(&mut field.value).desired_width(f32::INFINITY),
        )
    })
    .inner
}

fn preview(ui: &mut Ui, text: &str) {
    let end = text.floor_char_boundary(8192.min(text.len()));
    ui.colored_label(
        MUTED,
        if end < text.len() {
            tr("Read-only preview • first 8 KiB")
        } else {
            tr("Read-only preview")
        },
    );
    let mut snippet = &text[..end];
    ui.add(
        TextEdit::multiline(&mut snippet)
            .code_editor()
            .desired_width(f32::INFINITY),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, FullOutput, Pos2, RawInput, Rect, Shape};

    pub(crate) fn frame(ctx: &Context, app: &mut App, events: Vec<Event>) -> FullOutput {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(760., 480.))),
            // Three frames per click. Allow separate clicks before a double-click.
            predicted_dt: 0.09,
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.draw(ui));
        output.textures_delta.clear();
        output
    }

    pub(crate) fn label(output: &FullOutput, text: &str) -> Option<Pos2> {
        output.shapes.iter().find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == text => {
                let center = t.pos + t.galley.size() * 0.5;
                assert!(s.clip_rect.contains(center), "clipped text: {text}");
                Some(center)
            }
            _ => None,
        })
    }

    pub(crate) fn click(ctx: &Context, app: &mut App, text: &str) {
        click_with(ctx, app, text, egui::PointerButton::Primary);
    }

    pub(crate) fn click_with(
        ctx: &Context,
        app: &mut App,
        text: &str,
        button: egui::PointerButton,
    ) {
        modified_click(ctx, app, text, button, Modifiers::NONE);
    }

    fn modified_click(
        ctx: &Context,
        app: &mut App,
        text: &str,
        button: egui::PointerButton,
        modifiers: Modifiers,
    ) {
        let mut output = frame(ctx, app, vec![]);
        // The home preview and its dialogs can contain the same project or checkbox.
        if app.library.is_some()
            || (app.home.is_some() && (app.settings.open || app.project_dialog.is_some()))
        {
            output.shapes.reverse();
        }
        let pos = label(&output, text).unwrap_or_else(|| panic!("missing {text}"));
        click_at(ctx, app, pos, button, modifiers);
    }

    fn click_at(
        ctx: &Context,
        app: &mut App,
        pos: Pos2,
        button: egui::PointerButton,
        modifiers: Modifiers,
    ) {
        for pressed in [true, false] {
            frame(
                ctx,
                app,
                vec![
                    Event::ModifiersChanged(modifiers),
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers,
                    },
                ],
            );
        }
        if modifiers != Modifiers::NONE {
            frame(ctx, app, vec![Event::ModifiersChanged(Modifiers::NONE)]);
        }
    }

    pub(crate) fn shortcut(ctx: &Context, app: &mut App, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            frame(
                ctx,
                app,
                vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                }],
            );
        }
    }

    #[test]
    fn report_filters_symbols_and_reveals_nested_rows() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Explore the example");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Collapse all");
        click(&ctx, &mut app, "Compatibility");
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        for s in [
            "CT compatibility",
            "Standalone 1",
            "External 2",
            "Groups 2",
            "Table Lua inactive",
        ] {
            assert!(label(&out, s).is_some(), "{s}");
        }
        click(&ctx, &mut app, "Standalone 1");
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "#21  Time of day").is_some());
        assert!(label(&out, "#11  Energy").is_none());
        click(&ctx, &mut app, "Symbols (1)");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "demo");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "#12  Movement speed");
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.selected, Some(2));
        assert!(!doc.collapsed[0] && doc.report.is_none());
        assert_eq!(doc.table.to_xml().unwrap(), EXAMPLE);
        app.doc.as_mut().unwrap().table.entries[2].address.value = "[".into();
        shortcut(&ctx, &mut app, Key::I, Modifiers::COMMAND);
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Unsupported 1").is_some());
        shortcut(&ctx, &mut app, Key::D, Modifiers::COMMAND);
        shortcut(&ctx, &mut app, Key::Escape, Modifiers::NONE);
        let doc = app.doc.as_ref().unwrap();
        assert!(doc.report.is_none());
        assert_eq!(doc.table.entries.len(), 5);
    }

    #[test]
    fn change_type_from_inspector_and_undo_revert() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Explore the example");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Energy");
        click(&ctx, &mut app, "Edit type & pointer");
        frame(&ctx, &mut app, vec![]);
        // The inspector behind the modal also shows the current type.
        let mut top = frame(&ctx, &mut app, vec![]);
        top.shapes.reverse();
        click_at(
            &ctx,
            &mut app,
            label(&top, Kind::U32.name()).unwrap(),
            egui::PointerButton::Primary,
            Modifiers::NONE,
        );
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, Kind::Utf16.name());
        frame(&ctx, &mut app, vec![]);
        assert!(label(&frame(&ctx, &mut app, vec![]), "code units").is_some());
        click(&ctx, &mut app, "Apply");
        let plan = app.doc.as_ref().unwrap().table.watch(1).unwrap();
        assert_eq!((plan.kind, plan.bytes), (Kind::Utf16, 32));
        click(&ctx, &mut app, "Revert entry");
        assert!(!app.doc.as_ref().unwrap().table.changed());
        shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
        assert_eq!(app.doc.as_ref().unwrap().table.watch(1).unwrap(), plan);
        shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
        assert!(!app.doc.as_ref().unwrap().table.changed());
    }

    #[test]
    fn edit_a_duplicate_at_minimum_window_size() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Explore the example");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Movement speed");
        shortcut(&ctx, &mut app, Key::D, Modifiers::COMMAND);
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(3));
        shortcut(&ctx, &mut app, Key::E, Modifiers::COMMAND);
        assert!(app.doc.as_ref().unwrap().dialog.is_some());
        shortcut(&ctx, &mut app, Key::D, Modifiers::COMMAND);
        click(&ctx, &mut app, "Down");
        click(&ctx, &mut app, "Add offset");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Apply");
        let doc = app.doc.as_ref().unwrap();
        assert!(doc.dialog.is_none());
        assert_eq!(doc.table.entries.len(), 6);
        assert_eq!(doc.table.entries[3].offsets, ["0", "8", "20"]);
        assert_eq!(doc.table.entries[2].offsets, ["20", "8"]);
        shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
        assert_eq!(
            app.doc.as_ref().unwrap().table.entries[3].offsets,
            ["20", "8"]
        );
        shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.selected, Some(2));
        assert_eq!(doc.table.to_xml().unwrap(), EXAMPLE);
        click(&ctx, &mut app, "Edit type & pointer");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Remove");
        shortcut(&ctx, &mut app, Key::Escape, Modifiers::NONE);
        let doc = app.doc.as_ref().unwrap();
        assert!(doc.dialog.is_none());
        assert!(!doc.table.changed());
    }

    #[test]
    fn select_group_rename_and_undo_from_keyboard() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Explore the example");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Energy");
        modified_click(
            &ctx,
            &mut app,
            "Movement speed",
            egui::PointerButton::Primary,
            Modifiers::COMMAND,
        );
        assert!(label(&frame(&ctx, &mut app, vec![]), "2 selected").is_some());
        shortcut(&ctx, &mut app, Key::G, Modifiers::COMMAND);
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(1));
        frame(&ctx, &mut app, vec![Event::Text("Ski".into())]);
        frame(&ctx, &mut app, vec![Event::Text("lls".into())]);
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.table.entries[1].description.value, "Skills");
        assert_eq!(doc.table.entries[3].parent, Some(1));
        shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
        assert_eq!(
            app.doc.as_ref().unwrap().table.entries[1].description.value,
            "New group"
        );
        shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.table.to_xml().unwrap(), EXAMPLE);
        assert_eq!(doc.organization.extra.len(), 1);
        assert!(!doc.table.changed());
    }

    #[test]
    fn undo_added_and_removed_rows_and_empty_group() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "New group");
        frame(&ctx, &mut app, vec![]);
        assert_eq!(app.doc.as_ref().unwrap().table.entries[0].kind, "Group");
        click(&ctx, &mut app, "Remove new entry");
        assert!(app.doc.as_ref().unwrap().table.entries.is_empty());
        shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
        assert_eq!(app.doc.as_ref().unwrap().table.entries.len(), 1);
        shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
        assert!(!app.doc.as_ref().unwrap().table.changed());
        app.transfer(vec![Record {
            description: "Gold".into(),
            address: cheat_star::Address::parse("CAFE", Kind::I32, 1).unwrap(),
        }]);
        shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
        assert!(app.doc.unwrap().table.entries.is_empty());
    }

    #[test]
    fn menu_moves_entry_to_another_group() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Explore the example");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Energy");
        click(&ctx, &mut app, "Organize");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Move to");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "World  ·  #20");
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.selected, Some(4));
        assert_eq!(doc.table.entries[4].parent, Some(2));
        assert_eq!(doc.table.entries[4].description.value, "Energy");
    }

    #[test]
    fn move_from_menu_and_restore_selection() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Explore the example");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Energy");
        click(&ctx, &mut app, "Organize");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Move down");
        frame(&ctx, &mut app, vec![]);
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.selected, Some(2));
        assert_eq!(doc.table.entries[2].description.value, "Energy");
        shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(1));
        shortcut(&ctx, &mut app, Key::ArrowDown, Modifiers::ALT);
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(2));
        shortcut(&ctx, &mut app, Key::ArrowUp, Modifiers::ALT);
        assert_eq!(app.doc.as_ref().unwrap().table.to_xml().unwrap(), EXAMPLE);
        modified_click(
            &ctx,
            &mut app,
            "World",
            egui::PointerButton::Primary,
            Modifiers::SHIFT,
        );
        assert_eq!(app.doc.as_ref().unwrap().organization.extra.len(), 2);
    }

    #[test]
    #[ignore = "Requires one running native Dominions 6.40 game and DOM6_TABLE"]
    fn live_dominions_table() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        app.open(
            std::env::var_os("DOM6_TABLE")
                .expect("DOM6_TABLE must point to a compatible XML table")
                .into(),
        );
        assert!(app.doc.is_some(), "{:?}", app.error);
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Dominions 6");
        frame(&ctx, &mut app, vec![]);
        assert_eq!(cheat_star::dom6::Game::running().unwrap().len(), 1);
        click(&ctx, &mut app, "Connect");
        let out = frame(&ctx, &mut app, vec![]);
        let nation = app.live.current().expect("No nation connected");
        let doc = app.doc.as_ref().unwrap();
        for (resource, value) in cheat_star::dom6::RESOURCES.iter().zip(nation.values) {
            assert!(label(&out, &value.to_string()).is_some());
            let row = doc
                .table
                .entries
                .iter()
                .find(|e| e.description.value == *resource)
                .unwrap();
            let (display, location) = app.live.resource(row).unwrap();
            assert_eq!(display, value);
            assert_ne!(location, 0);
        }
        assert!(!doc.table.changed());
        let count = doc
            .table
            .entries
            .iter()
            .filter(|e| app.live.resource(e).is_some())
            .count();
        assert!(count >= 4);
        click(&ctx, &mut app, "Compatibility");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, &format!("Live {count}"));
        frame(&ctx, &mut app, vec![]);
        let report = frame(&ctx, &mut app, vec![]);
        assert!(label(&report, "Live").is_some());
        click(&ctx, &mut app, "Close");
        frame(&ctx, &mut app, vec![]);
        shortcut(&ctx, &mut app, Key::Comma, Modifiers::COMMAND);
        click(&ctx, &mut app, "Italiano");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Fine");
        let out = frame(&ctx, &mut app, vec![]);
        for name in ["Oro", "Gemme di fuoco", "Gemme d’aria", "Schiavi di sangue"] {
            assert!(label(&out, name).is_some(), "{name}");
        }
        click(&ctx, &mut app, "Disconnetti");
        assert!(app.live.current().is_none());
    }

    #[test]
    fn manual_address_can_create_and_remove_first_record() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Add address");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Add to table");
        assert!(app.doc.is_none());
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "e.g. 0x1234ABCD");
        frame(&ctx, &mut app, vec![Event::Text("0xF1234".into())]);
        click(&ctx, &mut app, "Add to table");
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.table.entries[0].address.value, "F1234");
        assert!(doc.table.changed());
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Remove new entry");
        assert!(app.doc.unwrap().table.entries.is_empty());
    }

    #[test]
    fn fixed_types_are_accessible_in_scanner_and_manual_address_picker() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, Kind::I32.name());
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, Kind::Fixed32x1000.name());
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Exact value · e.g. 1.125").is_some());
        click(&ctx, &mut app, "Add address");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "e.g. 0x1234ABCD");
        frame(&ctx, &mut app, vec![Event::Text("1234".into())]);
        click(&ctx, &mut app, Kind::I32.name());
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, Kind::Fixed32x100000.name());
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Add to table");
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.table.watch(0).unwrap().kind, Kind::Fixed32x100000);
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Remove new entry");
        assert!(app.doc.unwrap().table.entries.is_empty());
    }

    #[test]
    fn scanner_does_not_replace_open_document() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Explore the example");
        app.doc.as_mut().unwrap().table.entries[1].description.value = "Keep edits".to_owned();
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        assert!(!app.scanner.hidden);
        for text in ["Value scanner", "First scan", "Next scan", "Process"] {
            assert!(label(&out, text).is_some(), "missing {text}");
        }
        click(&ctx, &mut app, "Unknown initial value");
        assert!(label(&frame(&ctx, &mut app, vec![]), "Limit").is_some());
        click(&ctx, &mut app, "Scanner");
        assert!(app.scanner.hidden);
        assert!(app.doc.unwrap().table.changed());
    }

    #[test]
    fn right_click_targets_the_clicked_entry() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Explore the example");
        frame(&ctx, &mut app, vec![]);
        click_with(&ctx, &mut app, "Energy", egui::PointerButton::Secondary);
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Copy address").is_some());
        click(&ctx, &mut app, "Rename");
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![Event::Text("Stamina".into())]);
        assert_eq!(
            app.doc.unwrap().table.entries[1].description.value,
            "Stamina"
        );
    }

    #[test]
    fn rename_selected_entry_with_scanner_open() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Explore the example");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Movement speed");
        frame(
            &ctx,
            &mut app,
            vec![Event::Key {
                key: Key::F2,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        let out = frame(&ctx, &mut app, vec![Event::Text("Speed".into())]);
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.table.entries[2].description.value, "Speed");
        assert_eq!(doc.table.entries[1].description.value, "Energy");
        assert!(label(&out, "Value scanner").is_some());
    }

    #[test]
    fn example_selection_and_folding() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Explore the example");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Movement speed");
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(2));
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Offsets in table order").is_some());
        assert!(label(&out, "Save a copy").is_some());
        click(&ctx, &mut app, "Collapse all");
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Energy").is_none());
        click(&ctx, &mut app, "Expand all");
        assert!(label(&frame(&ctx, &mut app, vec![]), "Energy").is_some());
    }

    #[test]
    fn find_cycles_direct_matches_and_reveals_nested_selection_on_escape() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Explore the example");
        click(&ctx, &mut app, "Collapse all");
        shortcut(&ctx, &mut app, Key::F, Modifiers::COMMAND);
        frame(&ctx, &mut app, vec![Event::Text("DEMO".into())]);
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(1));
        assert!(label(&frame(&ctx, &mut app, vec![]), "1/2").is_some());
        shortcut(&ctx, &mut app, Key::Enter, Modifiers::NONE);
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(2));
        shortcut(&ctx, &mut app, Key::Enter, Modifiers::NONE);
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(1));
        shortcut(&ctx, &mut app, Key::Enter, Modifiers::SHIFT);
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(2));
        click(&ctx, &mut app, "↓");
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(1));
        shortcut(&ctx, &mut app, Key::Escape, Modifiers::NONE);
        let doc = app.doc.as_ref().unwrap();
        assert!(doc.query.is_empty() && !doc.collapsed[0] && doc.collapsed[3]);
        assert_eq!(doc.selected, Some(1));
        shortcut(&ctx, &mut app, Key::F, Modifiers::COMMAND);
        frame(&ctx, &mut app, vec![Event::Text("nothing".into())]);
        assert!(label(&frame(&ctx, &mut app, vec![]), "0/0").is_some());
        shortcut(&ctx, &mut app, Key::Enter, Modifiers::NONE);
        shortcut(&ctx, &mut app, Key::F, Modifiers::COMMAND);
        frame(&ctx, &mut app, vec![Event::Text("Energy".into())]);
        assert_eq!(app.doc.as_ref().unwrap().query, "Energy");
        click(&ctx, &mut app, "×");
        assert_eq!(app.doc.unwrap().table.to_xml().unwrap(), EXAMPLE);
    }

    #[test]
    fn batch_arrives_selected_and_can_be_grouped_and_undone() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Explore the example");
        app.transfer(
            ["1100", "1104", "1108"]
                .into_iter()
                .map(|hex| Record {
                    description: String::new(),
                    address: cheat_star::Address::parse(hex, Kind::I32, 1).unwrap(),
                })
                .collect(),
        );
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.selected, Some(5));
        assert_eq!(doc.organization.extra, [6, 7].into_iter().collect());
        shortcut(&ctx, &mut app, Key::G, Modifiers::COMMAND);
        let grouped = app.doc.as_ref().unwrap().table.to_xml().unwrap();
        let table = Table::parse(grouped).unwrap();
        assert!(table.entries[6..9].iter().all(|e| e.parent == Some(5)));
        shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
        shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
        assert_eq!(app.doc.unwrap().table.to_xml().unwrap(), EXAMPLE);
    }

    #[test]
    fn search_selects_a_visible_entry_and_lua_preview_is_bounded() {
        let ctx = Context::default();
        style(&ctx);
        let mut table = Table::parse(EXAMPLE.into()).unwrap();
        table.lua = Some("é".repeat(9000));
        let mut editor = Editor::new(table, None);
        editor.selected = None;
        let mut app = App {
            doc: Some(editor),
            ..Default::default()
        };
        frame(&ctx, &mut app, vec![]);
        frame(
            &ctx,
            &mut app,
            vec![Event::Key {
                key: Key::F,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            }],
        );
        frame(&ctx, &mut app, vec![Event::Text("time of day".into())]);
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(4));
        click(&ctx, &mut app, "Table Lua");
        assert!(
            label(
                &frame(&ctx, &mut app, vec![]),
                "Read-only preview • first 8 KiB"
            )
            .is_some()
        );
        assert_eq!(app.doc.unwrap().table.lua.unwrap().len(), 18000);
    }

    #[test]
    fn pending_edits_survive_failed_open_and_close_request() {
        let ctx = Context::default();
        let mut app = App::default();
        let mut table = Table::parse(EXAMPLE.into()).unwrap();
        table.entries[0].description.value = "Changed".into();
        app.doc = Some(Editor::new(table, None));
        app.request(Pending::Open("missing.CT".into()), &ctx);
        assert!(matches!(app.pending, Some(Pending::Open(_))));
        let action = app.pending.take().unwrap();
        app.execute(action, &ctx);
        assert!(app.error.is_some());
        let mut input = RawInput::default();
        input
            .viewports
            .get_mut(&input.viewport_id)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        ctx.run_ui(input, |ui| app.draw(ui)).textures_delta.clear();
        assert!(matches!(app.pending, Some(Pending::Close)));
        assert!(app.doc.unwrap().table.changed());
    }
}
