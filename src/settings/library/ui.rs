use super::{Dialog, Filter, Summary};
use crate::desktop::{ACCENT, App, MUTED, Pending, SURFACE, TEXT, filename, i18n::tr};
use cheat_star::compat::Status;
use eframe::egui::{
    self, Align, Button, Color32, Context, Label, Layout, RichText, ScrollArea, Ui, UiBuilder, vec2,
};
use std::time::Duration;

#[derive(Default)]
enum Action {
    #[default]
    None,
    Files,
    Folder,
    Refresh,
    Toggle(usize),
    Remove(usize),
    Link(usize),
    Compare(usize),
    Open(usize),
    Close,
}

impl App {
    pub(crate) fn open_library(&mut self) {
        self.library = Some(Dialog::new(&self.settings));
    }

    pub(crate) fn library_ui(&mut self, ctx: &Context) {
        if self.pending.is_some() {
            return;
        }
        let Some(mut library) = self.library.take() else {
            return;
        };
        library.poll();
        if library.task.is_some() {
            ctx.request_repaint_after(Duration::from_millis(45));
        }
        let mut action = Action::None;
        let modal = egui::Modal::new("table-library".into())
            .frame(
                egui::Frame::new()
                    .fill(crate::desktop::INK)
                    .inner_margin(14)
                    .corner_radius(10.),
            )
            .show(ctx, |ui| {
                if let Some(view) = &mut library.comparison {
                    if view.draw(ui, &library.rows) {
                        library.comparison = None;
                    }
                } else {
                    library.draw(ui, self.settings.project_name(), &mut action);
                }
            });
        if matches!(action, Action::Close)
            || (modal.should_close() && library.comparison.take().is_none())
        {
            return;
        }
        let result = match action {
            Action::Files => crate::desktop::picker()
                .pick_files()
                .map_or(Ok(()), |files| library.add(files)),
            Action::Folder => {
                if let Some(path) = rfd::FileDialog::new().pick_folder() {
                    library.folder(path);
                }
                Ok(())
            }
            Action::Refresh => {
                library.refresh();
                Ok(())
            }
            Action::Toggle(i) => library.toggle(i),
            Action::Remove(i) => library.remove(i),
            Action::Link(i) => {
                let path = &library.rows[i].path;
                self.settings.projects.link_active(path).map(|()| {
                    library.links = self.settings.projects.library_links();
                    library.refresh();
                })
            }
            Action::Compare(i) => {
                library.comparison =
                    Some(super::comparison::View::new(library.rows[i].path.clone()));
                Ok(())
            }
            Action::Open(i) => {
                self.request(Pending::Open(library.rows[i].path.clone()), ctx);
                return;
            }
            Action::None | Action::Close => Ok(()),
        };
        if let Err(e) = result {
            library.message = Some(format!("{e:#}"));
        }
        if !matches!(action, Action::None) {
            ctx.request_repaint();
        }
        self.library = Some(library);
    }
}

impl Dialog {
    fn draw(&mut self, ui: &mut Ui, project: Option<&str>, action: &mut Action) {
        let size = ui.ctx().content_rect().size();
        let width = (size.x - 64.).clamp(668., 980.);
        ui.set_width(width);
        let busy = self.task.is_some();
        let writable = self.read_error.is_none();
        ui.horizontal(|ui| {
            ui.heading(tr("Table library"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(tr("Close")).clicked() {
                    *action = Action::Close;
                }
                if ui.add_enabled(!busy, Button::new(tr("Refresh"))).clicked() {
                    *action = Action::Refresh;
                }
                if ui
                    .add_enabled(!busy && writable, Button::new(tr("Import folder…")))
                    .on_hover_text(tr("Includes .CT files in subfolders"))
                    .clicked()
                {
                    *action = Action::Folder;
                }
                if ui
                    .add_enabled(
                        !busy && writable,
                        Button::new(
                            RichText::new(tr("Import files…"))
                                .strong()
                                .color(crate::desktop::INK),
                        )
                        .fill(ACCENT),
                    )
                    .clicked()
                {
                    *action = Action::Files;
                }
            });
        });
        ui.separator();
        let input = ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .desired_width(f32::INFINITY)
                .hint_text(tr("File, folder, project, entry or address")),
        );
        if std::mem::take(&mut self.focus)
            || ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F))
        {
            crate::desktop::focus_text(&input, &self.query);
        }
        let mut reset = input.changed();
        ui.horizontal(|ui| {
            for (filter, text) in [
                (Filter::All, "All tables"),
                (Filter::Favorites, "Favorites"),
                (Filter::Duplicates, "Duplicates"),
                (Filter::Errors, "Errors"),
            ] {
                reset |= ui
                    .selectable_value(&mut self.filter, filter, tr(text))
                    .changed();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if busy {
                    ui.spinner();
                    ui.label(format!(
                        "{}  {}/{}",
                        tr("Analyzing…"),
                        self.completed,
                        self.rows.len()
                    ));
                } else {
                    ui.weak(tr("Static analysis. Scripts stay inactive."));
                }
            });
        });
        let height = (size.y - 218.).clamp(245., 480.);
        let shown = self.visible();
        if self.selected.is_none_or(|i| !shown.contains(&i)) {
            self.selected = shown.first().copied();
        }
        let (body, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
        let (mut list, mut detail) = body.split_left_right_at_x(body.left() + width * 0.49);
        list.max.x -= 5.;
        detail.min.x += 5.;
        for rect in [list, detail] {
            ui.painter().rect_filled(rect, 7., SURFACE);
        }
        let mut left = ui.new_child(UiBuilder::new().max_rect(list.shrink(10.)));
        left.set_clip_rect(list.intersect(ui.clip_rect()));
        self.list(&mut left, &shown, reset);
        let mut right = ui.new_child(UiBuilder::new().max_rect(detail.shrink(10.)));
        right.set_clip_rect(detail.intersect(ui.clip_rect()));
        if let Some(i) = self.selected {
            self.details(&mut right, i, project, action);
        } else {
            right.colored_label(
                MUTED,
                if self.rows.is_empty() {
                    tr("Import files or a folder to start.")
                } else {
                    tr("No matching tables.")
                },
            );
        }
        ui.horizontal(|ui| {
            ui.label(format!("{} / {}", shown.len(), self.rows.len()));
            if let Some(error) = &self.read_error {
                ui.colored_label(
                    Color32::LIGHT_RED,
                    tr("Cannot read the library. The file was left unchanged."),
                )
                .on_hover_text(crate::desktop::i18n::diagnostic(error));
            } else if let Some(message) = &self.message {
                ui.add(Label::new(RichText::new(message).color(Color32::LIGHT_RED)).truncate())
                    .on_hover_text(message);
            } else if self
                .rows
                .iter()
                .any(|r| matches!(&r.summary,Some(Ok(s)) if s.partial))
            {
                ui.weak(tr("Partial entry index"));
            } else if let Some(name) = project {
                ui.add(Label::new(RichText::new(name).color(ACCENT)).truncate());
            }
        });
    }

    fn list(&mut self, ui: &mut Ui, shown: &[usize], reset: bool) {
        let mut list = ScrollArea::vertical().id_salt("library-results");
        if reset {
            list = list.vertical_scroll_offset(0.);
        }
        list.show_rows(ui, 32., shown.len(), |ui, range| {
            for &i in &shown[range] {
                let row = &self.rows[i];
                let favorite = self.catalog.favorite(&row.path);
                let mut title = filename(&row.path);
                if favorite {
                    title.insert_str(0, "★  ");
                }
                let copies = self.copies(i).len();
                let (badge, color) = match &row.summary {
                    None => ("…".to_owned(), MUTED),
                    Some(Err(_)) => ("!".to_owned(), Color32::LIGHT_RED),
                    Some(Ok(s)) => (s.counts.iter().sum::<usize>().to_string(), MUTED),
                };
                let badge = if copies > 1 {
                    format!("×{copies}   {badge}")
                } else {
                    badge
                };
                let button = Button::selectable(
                    self.selected == Some(i),
                    RichText::new(title).color(if favorite { ACCENT } else { TEXT }),
                )
                .right_text(RichText::new(badge).color(color))
                .truncate();
                if ui
                    .add_sized([ui.available_width(), 32.], button)
                    .on_hover_text(row.path.display().to_string())
                    .clicked()
                {
                    self.selected = Some(i);
                }
            }
        });
    }

    fn details(&self, ui: &mut Ui, i: usize, project: Option<&str>, action: &mut Action) {
        let row = &self.rows[i];
        let favorite = self.catalog.favorite(&row.path);
        let imported = self.catalog.files.binary_search(&row.path).is_ok();
        ui.horizontal(|ui| {
            let title = if favorite {
                tr("Favorite")
            } else {
                tr("Add to favorites")
            };
            if ui
                .add_enabled(
                    self.read_error.is_none(),
                    Button::selectable(favorite, format!("★  {title}")),
                )
                .clicked()
            {
                *action = Action::Toggle(i);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let valid = matches!(row.summary, Some(Ok(_)));
                if ui
                    .add_enabled(
                        valid,
                        Button::new(
                            RichText::new(tr("Open a table"))
                                .strong()
                                .color(crate::desktop::INK),
                        )
                        .fill(ACCENT),
                    )
                    .clicked()
                {
                    *action = Action::Open(i);
                }
            });
        });
        let path = row.path.display().to_string();
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), 19.),
            Layout::right_to_left(Align::Center),
            |ui| {
                if ui
                    .add_enabled(
                        matches!(row.summary, Some(Ok(_))),
                        Button::new(tr("Compare…")).small(),
                    )
                    .clicked()
                {
                    *action = Action::Compare(i);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(
                        Label::new(RichText::new(filename(&row.path)).size(16.).color(TEXT))
                            .truncate(),
                    )
                    .on_hover_text(&path);
                });
            },
        );
        ui.add(Label::new(RichText::new(&path).size(12.).color(MUTED)).truncate())
            .on_hover_text(&path);
        ui.separator();
        ScrollArea::vertical()
            .id_salt(("library-info", i))
            .show(ui, |ui| {
                match &row.summary {
                    Some(Ok(s)) => {
                        s.preview(ui);
                        let mut matches = s.matching_entries(&self.query).peekable();
                        if matches.peek().is_some() {
                            ui.colored_label(ACCENT, tr("Matching entries"));
                            for title in matches.take(3) {
                                ui.add(Label::new(title).truncate()).on_hover_text(title);
                            }
                        }
                    }
                    Some(Err(e)) => {
                        ui.colored_label(Color32::LIGHT_RED, crate::desktop::i18n::diagnostic(e));
                    }
                    None => {
                        ui.weak(tr("Analyzing…"));
                    }
                }
                ui.separator();
                if !row.projects.is_empty() {
                    ui.label(format!("{} · {}", tr("Projects"), row.projects.join(", ")));
                }
                ui.horizontal_wrapped(|ui| {
                    if let Some(name) = project
                        && !row.projects.iter().any(|p| p == name)
                        && ui
                            .add_enabled(
                                self.task.is_none(),
                                Button::new(tr("Link to project")).small(),
                            )
                            .on_hover_text(name)
                            .clicked()
                    {
                        *action = Action::Link(i);
                    }
                    if imported {
                        if ui
                            .add_enabled(
                                self.read_error.is_none() && self.task.is_none(),
                                Button::new(tr("Remove from library")).small(),
                            )
                            .on_hover_text(tr(
                                "Remove this import only. Files and project links stay intact.",
                            ))
                            .clicked()
                        {
                            *action = Action::Remove(i);
                        }
                    } else {
                        ui.small(tr("Only project links remain. Manage them in Projects."));
                    }
                });
                let copies = self.copies(i);
                if copies.len() > 1 {
                    ui.colored_label(
                        ACCENT,
                        format!("{} · {}", tr("Identical files"), copies.len()),
                    );
                    for &other in copies {
                        if other != i {
                            ui.label(
                                RichText::new(self.rows[other].path.display().to_string())
                                    .size(12.)
                                    .color(MUTED),
                            );
                        }
                    }
                }
            });
    }
}

impl Summary {
    fn preview(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.strong(tr("Compatibility"));
            ui.weak(localized_format!(
                "{} entries",
                "{} voci",
                self.counts.iter().sum::<usize>()
            ));
            if self.lua {
                ui.colored_label(ACCENT, "Lua");
            }
        });
        egui::Grid::new("library-summary")
            .num_columns(4)
            .spacing(vec2(12., 2.))
            .min_row_height(16.)
            .show(ui, |ui| {
                for (i, (status, count)) in Status::ALL.into_iter().zip(self.counts).enumerate() {
                    ui.label(tr(status.label()));
                    let color = match status {
                        Status::Standalone => ACCENT,
                        Status::Unsupported if count > 0 => Color32::LIGHT_RED,
                        _ => TEXT,
                    };
                    ui.colored_label(color, count.to_string());
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
    }
}
