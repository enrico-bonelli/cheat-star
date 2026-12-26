use super::*;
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
impl Editor {
    pub(super) fn new(table: Table, path: Option<PathBuf>) -> Self {
        let count = table.entries.len();
        Self {
            support: None,
            collapsed: table.initial_folds(),
            table,
            path,
            query: String::new(),

            selected: (count > 0).then_some(0),
            dialog: None,
            report: None,
            organization: Default::default(),
            show_lua: false,
            watches: watch::Watches::default(),
            scripts: scripts::ScriptRunner::default(),
            add_requested: false,
            browse: None,
            find_pointers: None,
            find_access: None,
            request_script_toggle: None,
            request_allow_scripts: false,
            request_disallow_scripts: false,
            request_value_edit: None,
            request_value_freeze: None,
            reveal_added: false,
            rename: false,
        }
    }

    pub(super) fn poll_scripts(&mut self, ctx: &Context) -> bool {
        let changed = self.scripts.poll(ctx, &self.table, &mut self.collapsed);
        if changed {
            self.watches.refresh();
        }
        // Revoking permission or changing sessions can clear the VM without
        // producing a job report. Avoid comparing large maps on idle frames.
        let symbols = self.scripts.symbols();
        if changed || symbols.is_empty() {
            self.watches.sync_script_symbols(&self.table, symbols);
        }
        changed
    }

    pub(super) fn append(&mut self, records: Vec<impl Into<TableRecord>>) -> anyhow::Result<()> {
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
        self.scripts.remap(&self.table);
        Ok(())
    }

    pub(super) fn draw(&mut self, panes: &mut workspace::Row, find: bool, active: bool) {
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
        match self.scripts.header_controls(ui) {
            scripts::HeaderAction::None => {}
            scripts::HeaderAction::RequestConsent => self.request_allow_scripts = true,
            scripts::HeaderAction::RequestDisallow => self.request_disallow_scripts = true,
        }
        ui.separator();
        ScrollArea::vertical()
            .id_salt(("inspector", self.selected, self.show_lua))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.scripts.output_controls(ui);
                self.inspect(ui);
            });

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
                self.row(ui, index, &rows);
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
                let expand = self
                    .collapsed
                    .iter()
                    .enumerate()
                    .any(|(i, b)| *b && !self.table.entries[i].options().always_hide_children);
                if ui
                    .button(if expand {
                        tr("Expand all")
                    } else {
                        tr("Collapse all")
                    })
                    .clicked()
                {
                    self.organization.reset_selection();
                    for (i, slot) in self.collapsed.iter_mut().enumerate() {
                        *slot = if self.table.entries[i].options().always_hide_children {
                            true
                        } else {
                            !expand
                        };
                    }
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

    fn row(&mut self, ui: &mut Ui, index: usize, visible: &[usize]) {
        let entry = &self.table.entries[index];
        // Allocate with Sense::hover() ONLY so the [ ] toggle button's hit rect
        // is never overlapped or swallowed by a full-row Sense::click() underneath.
        let (rect, hover_resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::hover());
        let columns = Columns::new(rect);
        let selected = self.selected == Some(index) || self.organization.extra.contains(&index);
        let painter = ui.painter_at(rect);
        let group = entry.end > index + 1;
        let x = rect.left() + 10. + (entry.depth.min(5) as f32) * 11.;
        let y = rect.center().y;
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
        let entry_key = entry.key();
        let entry_opts = entry.options();
        let toggleable = scripts::is_toggleable(&self.table, index);
        let script_active = self.scripts.is_active(entry_key);
        let script_running = self.scripts.is_running(entry_key);
        let script_err = self.scripts.error(entry_key).map(str::to_owned);
        let can_toggle = self.scripts.can_execute();
        let toggle_clickable = !self.scripts.busy() && !self.scripts.modal_open();
        let has_script = entry.script.is_some();
        let frozen_val = self.watches.frozen_value(entry_key);
        let current = self
            .watches
            .value(index)
            .map(|s| s.replace(['\r', '\n'], " "));
        let kind = if has_script {
            "Script"
        } else {
            entry.custom_type.as_ref().unwrap_or(&entry.kind)
        };
        let address = entry.address.value.clone();
        let toggle_rect = toggleable.then(|| {
            let toggle_left = if group { x + 8. } else { x - 2. };
            egui::Rect::from_center_size(egui::pos2(toggle_left + 12., y), vec2(24., 20.))
        });
        let row_hovered = hover_resp.hovered() || ui.rect_contains_pointer(rect);
        if selected || row_hovered {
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
        let title_left = if toggleable {
            if group { x + 36. } else { x + 26. }
        } else {
            x + 11.
        };
        let draw = |left: f32, right: f32, text: &str, font: FontId, color: Color32| {
            let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
            job.wrap = egui::text::TextWrapping::truncate_at_width((right - left - 5.).max(1.));
            let galley = painter.layout_job(job);
            painter.galley(egui::pos2(left, y - galley.size().y / 2.), galley, color);
        };
        draw(
            title_left,
            columns.address,
            &title,
            FontId::proportional(13.),
            if group { ACCENT } else { TEXT },
        );
        draw(
            columns.address,
            columns.kind,
            &address,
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
        let (value_display, value_color) = if let Some(ref fval) = frozen_val {
            let shown = current.as_deref().unwrap_or(fval.as_str());
            (format!("[F] {shown}"), AMBER)
        } else if let Some(ref value) = current {
            (value.clone(), ACCENT)
        } else if let Some(status) = self.watches.status_text(index) {
            (status.to_owned(), MUTED)
        } else if toggleable {
            if script_running {
                ("…".to_owned(), AMBER)
            } else if script_err.is_some() {
                (tr("Error").to_owned(), Color32::LIGHT_RED)
            } else if script_active {
                (tr("Active").to_owned(), ACCENT)
            } else {
                ("—".to_owned(), MUTED)
            }
        } else {
            ("—".to_owned(), MUTED)
        };
        draw(
            columns.value,
            rect.right(),
            &value_display,
            FontId::monospace(12.),
            value_color,
        );

        let desc_editable = self.table.entries[index].description.editable();
        let hover_name = name.to_owned();

        // 1. Place and interact with the [ ] / [x] toggle button FIRST in its own disjoint rect.
        let mut toggle_clicked = false;
        let mut toggle_resp = None;
        if let Some(toggle_rect) = toggle_rect {
            let mut child_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("row-toggle", index))
                    .max_rect(toggle_rect)
                    .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
            );
            child_ui.spacing_mut().button_padding = vec2(2., 1.);
            let (glyph, glyph_color) = scripts::row_toggle_style(
                script_active,
                script_running,
                script_err.is_some(),
                can_toggle,
            );
            let hover = if script_running {
                tr("Script execution in progress")
            } else if script_active {
                tr("Deactivate script")
            } else if can_toggle {
                tr("Activate script")
            } else if !self.scripts.connected() {
                tr("Click to select a process and activate")
            } else {
                tr("Click to enable scripts and activate")
            };
            let btn = child_ui
                .add_enabled(
                    toggle_clickable,
                    Button::new(
                        RichText::new(glyph)
                            .monospace()
                            .size(11.5)
                            .color(glyph_color),
                    )
                    .frame(false)
                    .min_size(vec2(24., 20.)),
                )
                .on_hover_text(hover)
                .on_disabled_hover_text(self.scripts.disabled_hint());
            if btn.clicked() {
                toggle_clicked = true;
                self.selected = Some(index);
                self.organization.reset_selection();
                self.show_lua = false;
                if can_toggle {
                    let _ = self.scripts.toggle(ui.ctx(), &self.table, index);
                } else {
                    self.request_script_toggle = Some(index);
                }
            }
            if btn.secondary_clicked() {
                self.organization.click(
                    &mut self.selected,
                    index,
                    visible,
                    ui.input(|i| i.modifiers),
                    true,
                );
                self.show_lua = false;
            }
            toggle_resp = Some(btn);
        }

        // 2. Interact ONLY with the disjoint non-toggle portion(s) of the row.
        let (left_resp, response) = if let Some(tr_rect) = toggle_rect {
            let left_rect = egui::Rect::from_min_max(
                rect.min,
                egui::pos2(tr_rect.left().max(rect.left()), rect.max.y),
            );
            let right_rect = egui::Rect::from_min_max(
                egui::pos2(tr_rect.right().min(rect.right()), rect.min.y),
                rect.max,
            );
            let left = (left_rect.width() > 0.5)
                .then(|| ui.interact(left_rect, ui.id().with(("row-left", index)), Sense::click()));
            let right = ui.interact(
                right_rect,
                ui.id().with(("row-body", index)),
                Sense::click(),
            );
            (left, right)
        } else {
            (
                None,
                ui.interact(rect, ui.id().with(("row-body", index)), Sense::click()),
            )
        };

        let row_clicked = !toggle_clicked
            && (response.clicked() || left_resp.as_ref().is_some_and(egui::Response::clicked));
        let row_secondary = response.secondary_clicked()
            || left_resp
                .as_ref()
                .is_some_and(egui::Response::secondary_clicked);
        let row_double = !toggle_clicked
            && (response.double_clicked()
                || left_resp
                    .as_ref()
                    .is_some_and(egui::Response::double_clicked));
        let click_pos = response.interact_pointer_pos().or_else(|| {
            left_resp
                .as_ref()
                .and_then(egui::Response::interact_pointer_pos)
        });

        if row_clicked || row_secondary {
            if group
                && self.query.is_empty()
                && !entry_opts.always_hide_children
                && (row_double || row_clicked && click_pos.is_some_and(|p| p.x < x + 8.))
            {
                self.collapsed[index] = !self.collapsed[index];
            } else if !group && row_double {
                if click_pos.is_some_and(|p| p.x >= columns.value)
                    && self.watches.connected()
                    && let Ok(plan) = self.table.watch(index)
                {
                    if !self.watches.script_bound(&plan) && !self.watches.request_edit(entry_key) {
                        self.request_value_edit = Some(entry_key);
                    }
                    self.rename = false;
                } else {
                    self.rename = true;
                }
            }
            self.organization.click(
                &mut self.selected,
                index,
                visible,
                ui.input(|i| i.modifiers),
                row_secondary,
            );
            self.show_lua = false;
        }

        let draw_menu = |this: &mut Self, ui: &mut Ui| {
            if toggleable {
                let label = if script_active {
                    tr("Deactivate script")
                } else {
                    tr("Activate script")
                };
                if ui
                    .add_enabled(toggle_clickable, Button::new(label))
                    .clicked()
                {
                    if can_toggle {
                        let _ = this.scripts.toggle(ui.ctx(), &this.table, index);
                    } else {
                        this.request_script_toggle = Some(index);
                    }
                    ui.close();
                }
            }
            if let Ok(addr) = this.table.watch(index)
                && let Some(req) = this.watches.menu(ui, index, entry_key, addr)
            {
                match req {
                    watch::MenuRequest::Edit(key) => this.request_value_edit = Some(key),
                    watch::MenuRequest::Freeze(key) => this.request_value_freeze = Some(key),
                }
            }
            if let Some(target) = this.watches.memory_target(&this.table, index) {
                if ui.button(tr("Browse memory")).clicked() {
                    this.browse = Some(target);
                    ui.close();
                }
                if ui.button(tr("Find pointers to address")).clicked() {
                    this.find_pointers = Some(target);
                    ui.close();
                }
                if ui.button(tr("Find what writes to this address")).clicked() {
                    this.find_access =
                        Some((target.0, target.1, cheat_star::scan::WatchAccess::Write));
                    ui.close();
                }
                if ui.button(tr("Find what accesses this address")).clicked() {
                    this.find_access =
                        Some((target.0, target.1, cheat_star::scan::WatchAccess::ReadWrite));
                    ui.close();
                }
            }
            if desc_editable && ui.button(tr("Rename")).clicked() {
                this.rename = true;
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
            let resolved = this.watches.reading(index).map(|r| r.location);
            if let Some(at) = resolved
                && ui.button(tr("Copy resolved address")).clicked()
            {
                ui.ctx().copy_text(format!("{at:X}"));
                ui.close();
            }
            ui.separator();
            this.organization.actions(ui, &this.table, this.selected);
        };
        response.context_menu(|ui| draw_menu(self, ui));
        if let Some(left) = &left_resp {
            left.context_menu(|ui| draw_menu(self, ui));
        }
        if let Some(tbtn) = &toggle_resp {
            tbtn.context_menu(|ui| draw_menu(self, ui));
        }
        response.on_hover_ui(|ui| {
            ui.strong(&hover_name);
            if !address.is_empty() {
                ui.monospace(&address);
            }
            if let Some(value) = current {
                ui.label(value);
            }
            if let Some(fval) = frozen_val {
                ui.colored_label(
                    AMBER,
                    localized_format!("Frozen: {fval}", "Bloccato: {fval}"),
                );
            }
            if let Some(err) = script_err {
                let (detail, _) = i18n::split_native_profile(&err);
                let summary = detail
                    .split_once("\nstack traceback:")
                    .map_or(detail, |(text, _)| text);
                ui.colored_label(Color32::LIGHT_RED, i18n::lua_diagnostic(summary));
            }
        });
    }

    fn inspect(&mut self, ui: &mut Ui) {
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
        self.inspect_support(ui, i);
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
            self.scripts.remap(&self.table);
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
        let entry_key = entry.key();
        let is_empty_group = entry.kind == "Group" && entry.address.value.is_empty();
        let nested_count = entry.end - i - 1;
        let has_address = !entry.address.value.trim().is_empty() && entry.script.is_none();
        if changed_address || reverted {
            self.watches.remove(i);
            self.watches.unfreeze(entry_key);
            self.watches.revalidate(&self.table);
        }
        if is_empty_group {
            ui.colored_label(
                MUTED,
                localized_format!("{} nested entries", "{} voci annidate", nested_count),
            );
            if self.scripts.entry_controls(ui, &self.table, i) {
                self.request_script_toggle = Some(i);
            }
            return;
        }
        let target = self.watches.memory_target(&self.table, i);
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
                    self.watches.controls(ui, i, entry_key, address);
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
        if (self.table.entries[i].script.is_some() || scripts::is_toggleable(&self.table, i))
            && self.scripts.entry_controls(ui, &self.table, i)
        {
            self.request_script_toggle = Some(i);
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
