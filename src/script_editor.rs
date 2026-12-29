//! Resizable script editor for Auto Assembler / embedded Lua entries and Table Lua.
use crate::desktop::i18n::tr;
use crate::desktop::{ACCENT, AMBER, Editor, MUTED};
use eframe::egui::{self, Color32, Context, RichText, ScrollArea, TextEdit, vec2};

const AA_TEMPLATE: &str = "[ENABLE]\n\n[DISABLE]\n";
const LUA_TEMPLATE: &str = "{$lua}\nif syntaxcheck then return end\n[ENABLE]\n\n[DISABLE]\n";

pub enum Target {
    Entry(usize),
    NewEntry,
    TableLua,
}

pub struct Dialog {
    target: Target,
    title: String,
    description: String,
    text: String,
    validation: Option<Result<String, String>>,
    error: Option<String>,
}

impl Dialog {
    pub fn for_entry(index: usize, description: String, script: String) -> Self {
        let title = if description.is_empty() {
            tr("Edit script").into()
        } else {
            description.clone()
        };
        Self {
            target: Target::Entry(index),
            title,
            description,
            text: script,
            validation: None,
            error: None,
        }
    }

    pub fn new_entry() -> Self {
        Self::new_entry_with(tr("Auto Assemble script").into(), AA_TEMPLATE.into())
    }

    pub fn new_entry_with(description: String, script: String) -> Self {
        Self {
            target: Target::NewEntry,
            title: tr("New script").into(),
            description,
            text: script,
            validation: None,
            error: None,
        }
    }

    pub fn table_lua(source: String) -> Self {
        Self {
            target: Target::TableLua,
            title: tr("Table Lua").into(),
            description: String::new(),
            text: source,
            validation: None,
            error: None,
        }
    }
}

impl Editor {
    pub fn open_script_editor(&mut self, index: usize) {
        if let Some(entry) = self.table.entries.get(index)
            && let Some(script) = &entry.script
        {
            self.script_dialog = Some(Dialog::for_entry(
                index,
                entry.description.value.clone(),
                script.clone(),
            ));
        }
    }

    pub fn open_new_script_editor(&mut self) {
        self.script_dialog = Some(Dialog::new_entry());
    }

    pub fn open_new_script_with(&mut self, description: String, script: String) {
        self.script_dialog = Some(Dialog::new_entry_with(description, script));
    }

    pub fn open_table_lua_editor(&mut self) {
        if self.table.can_edit_lua() {
            self.script_dialog = Some(Dialog::table_lua(
                self.table.lua.clone().unwrap_or_default(),
            ));
        }
    }

    pub fn draw_script_dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.script_dialog.take() else {
            return;
        };
        let active_entry = match dialog.target {
            Target::Entry(i) => self.table.entries.get(i).is_some_and(|e| {
                self.scripts.is_active(e.key()) || self.scripts.is_running(e.key())
            }),
            _ => false,
        };
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        let heading = match dialog.target {
            Target::Entry(_) => format!("{} — {}", tr("Script editor"), dialog.title),
            Target::NewEntry => tr("New script").into(),
            Target::TableLua => tr("Edit Table Lua").into(),
        };
        egui::Window::new(heading)
            .id(egui::Id::new("script-editor-window"))
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_size(vec2(680., 460.))
            .min_size(vec2(420., 300.))
            .show(ctx, |ui| {
                if matches!(dialog.target, Target::NewEntry) {
                    ui.horizontal(|ui| {
                        ui.label(tr("Description"));
                        ui.add(
                            TextEdit::singleline(&mut dialog.description)
                                .desired_width(f32::INFINITY)
                                .hint_text(tr("Script description")),
                        );
                    });
                }
                if active_entry {
                    ui.colored_label(AMBER, tr("Deactivate this script before applying changes."));
                }
                ui.horizontal_wrapped(|ui| {
                    if !matches!(dialog.target, Target::TableLua) {
                        if ui.button(tr("AA template")).clicked() {
                            if dialog.text.trim().is_empty() {
                                dialog.text = AA_TEMPLATE.into();
                            } else {
                                dialog.text.push('\n');
                                dialog.text.push_str(AA_TEMPLATE);
                            }
                            dialog.validation = None;
                        }
                        if ui.button(tr("Lua template")).clicked() {
                            if dialog.text.trim().is_empty() {
                                dialog.text = LUA_TEMPLATE.into();
                            } else {
                                dialog.text.push('\n');
                                dialog.text.push_str(LUA_TEMPLATE);
                            }
                            dialog.validation = None;
                        }
                    }
                    if ui.button(tr("Validate")).clicked() {
                        dialog.validation = Some(match dialog.target {
                            Target::TableLua => cheat_star::lua::validate_lua_chunk(&dialog.text)
                                .map(|()| tr("Valid Lua syntax").into())
                                .map_err(|e| e.to_string()),
                            Target::Entry(_) | Target::NewEntry => {
                                cheat_star::lua::validate_entry_script(&dialog.text)
                                    .map_err(|e| e.to_string())
                            }
                        });
                    }
                    let lines = dialog.text.lines().count().max(1);
                    let bytes = dialog.text.len();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.colored_label(
                            MUTED,
                            localized_format!(
                                "{lines} lines · {bytes} B",
                                "{lines} righe · {bytes} B"
                            ),
                        );
                    });
                });
                if let Some(result) = &dialog.validation {
                    match result {
                        Ok(msg) => {
                            ui.colored_label(ACCENT, msg);
                        }
                        Err(err) => {
                            ui.colored_label(Color32::LIGHT_RED, err);
                        }
                    }
                }
                ui.separator();
                let editor_height = (ui.available_height() - 42.).max(140.);
                ScrollArea::both()
                    .id_salt("script-editor-scroll")
                    .max_height(editor_height)
                    .show(ui, |ui| {
                        let resp = ui.add(
                            TextEdit::multiline(&mut dialog.text)
                                .code_editor()
                                .desired_width(f32::INFINITY)
                                .desired_rows(18),
                        );
                        if resp.changed() {
                            dialog.validation = None;
                            dialog.error = None;
                        }
                    });
                if let Some(err) = &dialog.error {
                    ui.colored_label(Color32::LIGHT_RED, crate::desktop::i18n::diagnostic(err));
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let apply_btn = ui.add_enabled(
                        !active_entry,
                        egui::Button::new(
                            RichText::new(tr("Apply"))
                                .color(crate::desktop::INK)
                                .strong(),
                        )
                        .fill(ACCENT),
                    );
                    apply = apply_btn.clicked();
                    cancel = ui.button(tr("Cancel")).clicked();
                });
            });
        if apply && !active_entry {
            let result: anyhow::Result<()> = match dialog.target {
                Target::Entry(index) => match self.table.set_script(index, dialog.text.clone()) {
                    Ok(Some(old)) => {
                        self.organization.remember_value(index, old);
                        self.support = None;
                        self.scripts.remap(&self.table);
                        Ok(())
                    }
                    Ok(None) => Ok(()),
                    Err(err) => Err(err),
                },
                Target::NewEntry => {
                    let before = self.snapshot();
                    match self
                        .table
                        .add_script(dialog.description.clone(), dialog.text.clone())
                    {
                        Ok(index) => {
                            self.organization.remember(before, None);
                            self.organization.reset_selection();
                            self.collapsed.resize(self.table.entries.len(), false);
                            self.selected = Some(index);
                            self.show_lua = false;
                            self.reveal_added = true;
                            self.support = None;
                            self.scripts.remap(&self.table);
                            Ok(())
                        }
                        Err(err) => Err(err),
                    }
                }
                Target::TableLua => {
                    let prev = self.table.lua.clone();
                    match self.table.set_lua(Some(dialog.text.clone())) {
                        Ok(true) => {
                            self.organization.remember_lua(prev);
                            self.support = None;
                            self.scripts.remap(&self.table);
                            Ok(())
                        }
                        Ok(false) => Ok(()),
                        Err(err) => Err(err),
                    }
                }
            };
            match result {
                Ok(()) => {
                    ctx.request_repaint();
                    return;
                }
                Err(err) => dialog.error = Some(err.to_string()),
            }
        }
        if open && !cancel {
            self.script_dialog = Some(dialog);
        }
    }
}
