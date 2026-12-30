//! Selection, table commands and bounded, document-local undo.
use crate::desktop::Editor;
use crate::desktop::i18n::tr;
use cheat_star::{Arrange, Entry, Outline, Table};
use eframe::egui::{self, Context, Key, Modifiers, Ui};
use std::collections::{BTreeSet, HashMap, VecDeque};

#[derive(Clone, Copy)]
pub enum Command {
    Arrange(Arrange),
    NewGroup,
    NewScript,
    Repair,
    Duplicate,
    Delete,
    Edit,
    Undo,
}

pub struct Snapshot {
    outline: Outline,
    collapsed: Vec<bool>,
    selected: Option<usize>,
    extra: BTreeSet<usize>,
}

enum Undo {
    Structure(Snapshot, Vec<Entry>),
    Value(usize, Box<Entry>),
    Values(Vec<(usize, Entry)>),
    Fields(usize, String, String),
    TableLua(Option<String>),
    /// The whole table, before an agent changed it.
    Table(Box<Table>, Vec<bool>, Option<usize>),
}

#[derive(Default)]
pub struct State {
    pub extra: BTreeSet<usize>,
    anchor: Option<usize>,
    pub pending: Option<Command>,
    history: VecDeque<Undo>,
    focus: Option<egui::Id>,
    editing: Option<egui::Id>,
}

impl State {
    fn push(&mut self, undo: Undo) {
        self.history.push_back(undo);
        self.editing = None;
        // Limit both the number of commands and retained outlines on big tables.
        let mut cost = 0usize;
        let mut keep = 0;
        for change in self.history.iter().rev() {
            cost += match change {
                Undo::Structure(snapshot, removed) => {
                    snapshot.collapsed.len() * 32
                        + snapshot.extra.len() * 32
                        + removed.len() * std::mem::size_of::<Entry>()
                }
                Undo::Value(_, e) => {
                    std::mem::size_of::<Entry>()
                        + e.description.value.len() * 2
                        + e.address.value.len() * 2
                        + e.offsets.iter().map(String::len).sum::<usize>()
                }
                Undo::Values(entries) => entries
                    .iter()
                    .map(|(_, e)| {
                        std::mem::size_of::<Entry>() + e.script.as_ref().map_or(0, String::len)
                    })
                    .sum(),
                Undo::Fields(_, desc, addr) => desc.len() + addr.len(),
                Undo::TableLua(text) => text.as_ref().map_or(0, String::len),
                Undo::Table(table, ..) => {
                    table
                        .entries
                        .iter()
                        .map(|e| {
                            std::mem::size_of::<Entry>() + e.script.as_ref().map_or(0, String::len)
                        })
                        .sum::<usize>()
                        + table.lua.as_ref().map_or(0, String::len)
                        + table.comments.as_ref().map_or(0, String::len)
                }
            };
            if keep == 64 || (keep > 0 && cost > 16 * 1024 * 1024) {
                break;
            }
            keep += 1;
        }
        self.history.drain(..self.history.len() - keep);
    }

    pub fn fields(
        &mut self,
        index: usize,
        before: (String, String),
        focus: Option<egui::Id>,
        changed: bool,
    ) {
        if self.focus != focus {
            self.editing = None;
        }
        self.focus = focus;
        if changed && (focus.is_none() || self.editing != focus) {
            self.push(Undo::Fields(index, before.0, before.1));
            self.editing = focus;
        }
    }

    pub fn remember_value(&mut self, index: usize, entry: Entry) {
        self.push(Undo::Value(index, Box::new(entry)));
    }

    pub fn remember(&mut self, before: Snapshot, removed: Option<Entry>) {
        self.push(Undo::Structure(before, removed.into_iter().collect()));
    }

    pub fn remember_deleted(&mut self, before: Snapshot, removed: Vec<Entry>) {
        self.push(Undo::Structure(before, removed));
    }

    pub fn remember_lua(&mut self, previous: Option<String>) {
        self.push(Undo::TableLua(previous));
    }

    pub fn reset_selection(&mut self) {
        self.extra.clear();
        self.anchor = None;
        self.editing = None;
    }

    pub fn click(
        &mut self,
        primary: &mut Option<usize>,
        index: usize,
        visible: &[usize],
        modifiers: Modifiers,
        right: bool,
    ) {
        let included = *primary == Some(index) || self.extra.contains(&index);
        let anchor = self.anchor.or(*primary).unwrap_or(index);
        if right && included {
            if let Some(old) = *primary {
                self.extra.insert(old);
            }
        } else if !right && modifiers.shift {
            if !modifiers.command {
                self.extra.clear();
            }
            let range = anchor.min(index)..=anchor.max(index);
            self.extra
                .extend(visible.iter().copied().filter(|i| range.contains(i)));
            self.anchor = Some(anchor);
        } else if !right && modifiers.command {
            self.anchor = Some(index);
            if included {
                if *primary == Some(index) {
                    *primary = self.extra.pop_first();
                } else {
                    self.extra.remove(&index);
                }
                return;
            }
            if let Some(old) = *primary {
                self.extra.insert(old);
            }
        } else {
            self.extra.clear();
            self.anchor = Some(index);
        }
        *primary = Some(index);
        self.extra.remove(&index);
        self.editing = None;
    }

    /// Commands for the selected rows. `steps` adds moving by one place.
    pub fn actions(&mut self, ui: &mut Ui, table: &Table, selected: Option<usize>, steps: bool) {
        let Some(index) = selected else { return };
        if self.extra.is_empty()
            && table.entries[index].can_configure()
            && ui
                .button(tr("Edit type & pointer"))
                .on_hover_text("Ctrl+E")
                .clicked()
        {
            self.pending = Some(Command::Edit);
            ui.close();
        }
        if self.extra.is_empty()
            && table.entries[index].script.is_some()
            && ui
                .button(tr("Edit script"))
                .on_hover_text("Ctrl+E")
                .clicked()
        {
            self.pending = Some(Command::Edit);
            ui.close();
        }
        ui.separator();
        if ui.button(tr("Duplicate")).on_hover_text("Ctrl+D").clicked() {
            self.pending = Some(Command::Duplicate);
            ui.close();
        }
        for (title, action, hint) in [
            (tr("Group selection"), Arrange::Group, "Ctrl+G"),
            (tr("Move up"), Arrange::Up, "Alt+Up"),
            (tr("Move down"), Arrange::Down, "Alt+Down"),
        ] {
            if !steps && !matches!(action, Arrange::Group) {
                continue;
            }
            if ui.button(title).on_hover_text(hint).clicked() {
                self.pending = Some(Command::Arrange(action));
                ui.close();
            }
        }
        ui.menu_button(tr("Move to"), |ui| {
            let mut destination = |ui: &mut Ui, target, label: String| {
                if ui.button(label).clicked() {
                    self.pending = Some(Command::Arrange(Arrange::MoveTo(target)));
                    ui.close();
                }
            };
            destination(ui, None, tr("Top level").into());
            egui::ScrollArea::vertical()
                .max_height(220.)
                .show(ui, |ui| {
                    let mut skip = 0;
                    for (i, e) in table.entries.iter().enumerate() {
                        if i < skip {
                            continue;
                        }
                        if index == i || self.extra.contains(&i) {
                            skip = e.end;
                            continue;
                        }
                        if e.kind == "Group" {
                            destination(
                                ui,
                                Some(i),
                                format!(
                                    "{}{}  ·  #{}",
                                    "  ".repeat(e.depth.min(5)),
                                    e.description.value,
                                    e.id
                                ),
                            );
                        }
                    }
                });
        });
        ui.separator();
        if ui.button(tr("Delete")).on_hover_text("Del").clicked() {
            self.pending = Some(Command::Delete);
            ui.close();
        }
    }

    /// Undo changes to several scripts at once.
    pub fn remember_values(&mut self, before: Vec<(usize, Entry)>) {
        self.push(Undo::Values(before));
    }

    pub fn menu(&mut self, ui: &mut Ui, table: &Table, selected: Option<usize>, connected: bool) {
        let wide = ui.available_width() >= 640.;
        if wide {
            ui.strong(tr("Address table"));
        }
        ui.menu_button(tr("Organize"), |ui| {
            if ui
                .add_enabled(!self.history.is_empty(), egui::Button::new(tr("Undo edit")))
                .on_hover_text("Ctrl+Z")
                .clicked()
            {
                self.pending = Some(Command::Undo);
                ui.close();
            }
            if ui
                .button(tr("New group"))
                .on_hover_text(tr("Create an empty top-level group"))
                .clicked()
            {
                self.pending = Some(Command::NewGroup);
                ui.close();
            }
            if ui
                .button(tr("New script"))
                .on_hover_text(tr("Create a new Auto Assembler or Lua script entry"))
                .clicked()
            {
                self.pending = Some(Command::NewScript);
                ui.close();
            }
            if ui
                .add_enabled(
                    connected,
                    egui::Button::new(tr("Repair for this game version…")),
                )
                .on_hover_text(tr(
                    "Find where the scripts and pointers of this table lead in this game",
                ))
                .on_disabled_hover_text(tr("Select a process first"))
                .clicked()
            {
                self.pending = Some(Command::Repair);
                ui.close();
            }
            ui.separator();
            self.actions(ui, table, selected, true);
        })
        .response
        .on_hover_text(tr("Ctrl+click to toggle rows · Shift+click for a range"));
        if wide {
            if ui
                .add_enabled(selected.is_some(), egui::Button::new(tr("Group")))
                .on_hover_text(tr("Group selection · Ctrl+G"))
                .clicked()
            {
                self.pending = Some(Command::Arrange(Arrange::Group));
            }
            if ui
                .add_enabled(!self.history.is_empty(), egui::Button::new(tr("Undo edit")))
                .on_hover_text("Ctrl+Z")
                .clicked()
            {
                self.pending = Some(Command::Undo);
            }
        }
    }

    pub fn shortcuts(&mut self, ctx: &Context) {
        let typing = ctx.text_edit_focused();
        let inspector = self.focus.is_some() && self.focus == ctx.memory(|m| m.focused());
        ctx.input_mut(|input| {
            if (!typing || inspector) && input.consume_key(Modifiers::COMMAND, Key::Z) {
                self.pending = Some(Command::Undo);
            } else if !typing {
                if input.consume_key(Modifiers::COMMAND, Key::D) {
                    self.pending = Some(Command::Duplicate);
                } else if input.consume_key(Modifiers::COMMAND, Key::E) {
                    self.pending = Some(Command::Edit);
                } else if input.consume_key(Modifiers::NONE, Key::Delete) {
                    self.pending = Some(Command::Delete);
                }
                for (mods, key, action) in [
                    (Modifiers::COMMAND, Key::G, Arrange::Group),
                    (Modifiers::ALT, Key::ArrowUp, Arrange::Up),
                    (Modifiers::ALT, Key::ArrowDown, Arrange::Down),
                ] {
                    if input.consume_key(mods, key) {
                        self.pending = Some(Command::Arrange(action));
                    }
                }
            }
        });
    }
}

impl Editor {
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            outline: self.table.outline(),
            collapsed: self.collapsed.clone(),
            selected: self.selected,
            extra: self.organization.extra.clone(),
        }
    }

    pub(super) fn reveal_selection(&mut self) {
        self.organization.anchor = None;
        self.organization.editing = None;
        self.show_lua = false;
        self.query.clear();
        self.reveal_added = true;
        for i in self
            .selected
            .into_iter()
            .chain(self.organization.extra.iter().copied())
        {
            let mut parent = self.table.entries[i].parent;
            while let Some(p) = parent {
                self.collapsed[p] = false;
                parent = self.table.entries[p].parent;
            }
        }
    }

    pub fn execute_command(&mut self, command: Command) -> anyhow::Result<()> {
        if matches!(command, Command::Undo) {
            return self.undo();
        }
        if matches!(command, Command::Edit) {
            if self.organization.extra.is_empty()
                && let Some(i) = self.selected
            {
                if self.table.entries[i].script.is_some() {
                    self.open_script_editor(i);
                } else {
                    self.dialog = self.table.entries[i]
                        .settings()
                        .map(|settings| crate::desktop::value_editor::Dialog::new(i, settings));
                }
            }
            return Ok(());
        }
        if matches!(command, Command::NewScript) {
            self.open_new_script_editor();
            return Ok(());
        }
        if self.selected.is_none() && !matches!(command, Command::NewGroup) {
            return Ok(());
        }
        let before = self.snapshot();
        let keys: Vec<_> = self.table.entries.iter().map(Entry::key).collect();
        let indices: Vec<_> = self
            .selected
            .into_iter()
            .chain(self.organization.extra.iter().copied())
            .collect();
        let mut copies = Vec::new();
        let mut deleted = Vec::new();
        let first_selected = indices.iter().copied().min();
        match command {
            Command::Duplicate => copies = self.table.duplicate(&indices)?,
            Command::Delete => {
                // Prevent orphaning live patches by refusing deletion while a
                // script inside the selected subtrees is active or running.
                for &root in &indices {
                    if let Some(entry) = self.table.entries.get(root) {
                        for i in root..entry.end {
                            let key = self.table.entries[i].key();
                            anyhow::ensure!(
                                !self.scripts.is_active(key) && !self.scripts.is_running(key),
                                "Deactivate active scripts before deleting them"
                            );
                        }
                    }
                }
                for &root in &indices {
                    if let Some(entry) = self.table.entries.get(root) {
                        for i in root..entry.end {
                            self.watches.unfreeze(self.table.entries[i].key());
                        }
                    }
                }
                deleted = self.table.delete(&indices)?;
            }
            Command::NewGroup => {
                self.table.arrange(&[], Arrange::Group)?;
            }
            Command::Arrange(action) => {
                if !self.table.arrange(&indices, action)? {
                    return Ok(());
                }
            }
            Command::Undo | Command::Edit | Command::NewScript | Command::Repair => {
                unreachable!()
            }
        }
        let positions: HashMap<_, _> = self
            .table
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.key(), i))
            .collect();
        self.collapsed = self.table.initial_folds();
        self.support = None;
        for (old, key) in keys.iter().enumerate() {
            if let Some(&pos) = positions.get(key) {
                self.collapsed[pos] = before.collapsed[old];
            }
        }
        self.watches.remap(&keys, &self.table);
        self.scripts.remap(&self.table);
        self.organization.reset_selection();
        if matches!(command, Command::Delete) {
            self.selected = self
                .table
                .entries
                .len()
                .checked_sub(1)
                .map(|last| first_selected.unwrap_or(0).min(last));
            self.organization.remember_deleted(before, deleted);
            self.reveal_selection();
            return Ok(());
        }
        if let Some((&first, others)) = copies.split_first() {
            self.selected = Some(first);
            self.organization.extra.extend(others.iter().copied());
        } else if matches!(
            command,
            Command::NewGroup | Command::Arrange(Arrange::Group)
        ) {
            self.selected = self
                .table
                .entries
                .iter()
                .enumerate()
                .max_by_key(|(_, e)| e.key())
                .map(|(i, _)| i);
            self.rename = true;
        } else {
            self.selected = self.selected.map(|i| positions[&keys[i]]);
            self.organization
                .extra
                .extend(before.extra.iter().map(|&i| positions[&keys[i]]));
        }
        self.organization.remember(before, None);
        self.reveal_selection();
        Ok(())
    }

    /// Show the table that an agent has changed. One undo brings the old back.
    pub(super) fn exchange_table(&mut self, table: Table) {
        let known: BTreeSet<_> = self.table.entries.iter().map(Entry::key).collect();
        let folds: HashMap<_, _> = self
            .table
            .entries
            .iter()
            .zip(&self.collapsed)
            .map(|(e, fold)| (e.key(), *fold))
            .collect();
        let selected = self
            .selected
            .and_then(|i| self.table.entries.get(i))
            .map(Entry::key);
        let folded = self.collapsed.clone();
        let old = self.put_table(table);
        let undo = Undo::Table(Box::new(old), folded, self.selected);
        self.organization.push(undo);
        self.collapsed = self.table.initial_folds();
        for (fold, entry) in self.collapsed.iter_mut().zip(&self.table.entries) {
            if let Some(old) = folds.get(&entry.key()) {
                *fold = *old;
            }
        }
        let entries = &self.table.entries;
        let added = entries.iter().position(|e| !known.contains(&e.key()));
        let place = || entries.iter().position(|e| Some(e.key()) == selected);
        self.selected = added.or_else(place);
        self.organization.reset_selection();
        self.rename = false;
        self.support = None;
        self.reveal_selection();
    }

    /// Returns the previous table.
    fn put_table(&mut self, table: Table) -> Table {
        let old = std::mem::replace(&mut self.table, table);
        let kept: BTreeSet<_> = self.table.entries.iter().map(Entry::key).collect();
        let keys: Vec<_> = old.entries.iter().map(Entry::key).collect();
        for key in keys.iter().filter(|key| !kept.contains(key)) {
            self.watches.unfreeze(*key);
        }
        self.watches.remap(&keys, &self.table);
        self.scripts.remap(&self.table);
        old
    }

    fn undo(&mut self) -> anyhow::Result<()> {
        let Some(next) = self.organization.history.back() else {
            return Ok(());
        };
        let touches_live = |index: usize| {
            self.table.entries.get(index).is_some_and(|e| {
                let key = e.key();
                self.scripts.is_active(key) || self.scripts.is_running(key)
            })
        };
        let blocked = match next {
            Undo::Value(index, _) => touches_live(*index),
            Undo::Values(entries) => entries.iter().any(|(i, _)| touches_live(*i)),
            Undo::Fields(index, _, _) => touches_live(*index),
            Undo::TableLua(_) => self.scripts.engaged(),
            Undo::Table(old, ..) => {
                self.scripts.engaged()
                    && (old.lua != self.table.lua
                        || self.table.entries.iter().any(|e| {
                            let key = e.key();
                            (self.scripts.is_active(key) || self.scripts.is_running(key))
                                && !old
                                    .entries
                                    .iter()
                                    .any(|o| o.key() == key && o.script == e.script)
                        }))
            }
            Undo::Structure(snapshot, _) => self.table.entries.iter().any(|e| {
                let key = e.key();
                (self.scripts.is_active(key) || self.scripts.is_running(key))
                    && !snapshot.outline.contains(key)
            }),
        };
        anyhow::ensure!(
            !blocked,
            "{}",
            tr("Deactivate active scripts before undoing this change.")
        );
        let Some(change) = self.organization.history.pop_back() else {
            return Ok(());
        };
        self.rename = false;
        self.support = None;
        match change {
            Undo::Structure(snapshot, removed) => {
                let keys: Vec<_> = self.table.entries.iter().map(Entry::key).collect();
                self.table.restore_entries(snapshot.outline, removed)?;
                self.collapsed = snapshot.collapsed;
                self.selected = snapshot.selected;
                self.organization.extra = snapshot.extra;
                self.watches.remap(&keys, &self.table);
                self.scripts.remap(&self.table);
            }
            Undo::Value(index, old) => {
                self.table.entries[index] = *old;
                self.scripts.remap(&self.table);
                self.watches.revalidate(&self.table);
                self.selected = Some(index);
                self.organization.extra.clear();
            }
            Undo::Values(entries) => {
                for (index, old) in entries {
                    self.table.entries[index] = old;
                }
                self.scripts.remap(&self.table);
                self.watches.revalidate(&self.table);
            }
            Undo::Fields(index, desc, addr) => {
                let e = &mut self.table.entries[index];
                e.description.value = desc;
                e.address.value = addr;
                self.watches.revalidate(&self.table);
                self.selected = Some(index);
                self.organization.extra.clear();
            }
            Undo::TableLua(previous) => {
                let _ = self.table.set_lua(previous);
                self.scripts.remap(&self.table);
            }
            Undo::Table(table, collapsed, selected) => {
                self.put_table(*table);
                self.collapsed = collapsed;
                self.selected = selected;
                self.organization.reset_selection();
            }
        }
        self.reveal_selection();
        Ok(())
    }
}
