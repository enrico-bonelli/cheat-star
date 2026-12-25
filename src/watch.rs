use crate::desktop::i18n::tr;
use crate::desktop::{ACCENT, AMBER, MUTED, primary};
use anyhow::{Context, ensure};
use cheat_star::{
    Address, Record, Table,
    scan::{AccessError, Freezer, Kind, Process, Reading, Session, Watch},
};
use eframe::egui::{self, Color32, Ui};
use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

const INTERVAL: Duration = Duration::from_secs(1);
pub const LIMIT: usize = 256;

struct Item {
    plan: Watch,
    reading: Option<anyhow::Result<Reading>>,
}

#[derive(Default)]
pub struct Watches {
    pending: super::sampling::Pending<Vec<anyhow::Result<Reading>>>,
    session: Weak<Session>,
    process: Option<Process>,
    items: BTreeMap<usize, Item>,
    freezer: Option<Freezer>,
    freeze_error: Option<String>,
    edit_key: Option<usize>,
    focus_edit: Option<usize>,
    edit_value: String,
    write_error: Option<String>,
    symbols: BTreeMap<String, u64>,
    symbol_input: (String, String),
    last: Option<Instant>,
    error: Option<String>,
}

impl Watches {
    pub fn bind(&mut self, session: Option<&Arc<Session>>) {
        let next = session.map(Arc::downgrade).unwrap_or_default();
        if !self.session.ptr_eq(&next) {
            if let Some(freezer) = self.freezer.take() {
                freezer.stop();
            }
            self.freeze_error = None;
            self.write_error = None;
            self.focus_edit = None;
            let same_process =
                self.process.is_some() && self.process.as_ref() == session.map(|s| s.process());
            if same_process {
                self.session = next;
                self.pending.invalidate();
                self.last = None;
                self.error = None;
            } else {
                *self = Self {
                    session: next,
                    process: session.map(|s| s.process().clone()),
                    ..Default::default()
                };
            }
        }
    }

    pub fn add(&mut self, index: usize, address: Watch) {
        if self.session.upgrade().is_some() && self.items.len() < LIMIT {
            self.items.insert(
                index,
                Item {
                    plan: address,
                    reading: None,
                },
            );
            self.pending.invalidate();
            self.last = None;
        }
    }

    pub fn remove(&mut self, index: usize) {
        self.pending.invalidate();
        self.items.remove(&index);
    }

    pub fn remap(&mut self, old_keys: &[usize], table: &Table) {
        if self.items.is_empty() && self.freezer.is_none() {
            return;
        }
        let mut by_key: BTreeMap<_, _> = std::mem::take(&mut self.items)
            .into_iter()
            .map(|(i, item)| (old_keys[i], item))
            .collect();
        for (i, entry) in table.entries.iter().enumerate() {
            if let Some(item) = by_key.remove(&entry.key()) {
                self.items.insert(i, item);
            }
        }
        if let Some(edit_key) = self.edit_key
            && !table.entries.iter().any(|e| e.key() == edit_key)
        {
            self.edit_key = None;
        }
        self.revalidate(table);
    }

    /// Re-key frozen entries and inspector edit state when a table is re-parsed
    /// in place (e.g. `save_copy`), preserving row positions across fresh entry keys.
    pub fn rekey(&mut self, old_keys: &[usize], table: &Table) {
        let key_map: BTreeMap<usize, usize> = old_keys
            .iter()
            .copied()
            .zip(table.entries.iter().map(cheat_star::Entry::key))
            .collect();
        if let Some(freezer) = &self.freezer {
            freezer.remap(&key_map);
        }
        if let Some(edit_key) = self.edit_key {
            self.edit_key = key_map.get(&edit_key).copied();
        }
        self.revalidate(table);
    }

    pub fn memory_target(
        &self,
        table: &Table,
        index: usize,
        live: &crate::desktop::Live,
    ) -> Option<(u64, Kind)> {
        let session = self.session.upgrade()?;
        let entry = &table.entries[index];
        if let Some(reading) = self.reading(index) {
            return Some((reading.location, table.watch(index).ok()?.kind));
        }
        if let Some(addr) = entry.direct_address() {
            return Some((addr.location, addr.kind));
        }
        // The game monitor is independent of the scanner. Never pass a
        // profile address across two different process sessions.
        live.connected(session.process()).then_some(())?;
        live.resource(entry).map(|(_, at)| (at, Kind::I32))
    }

    pub fn contains(&self, index: usize) -> bool {
        self.items.contains_key(&index)
    }

    pub fn is_frozen(&self, key: usize) -> bool {
        self.freezer.as_ref().is_some_and(|f| f.contains(key))
    }

    pub fn frozen_value(&self, key: usize) -> Option<String> {
        self.freezer.as_ref().and_then(|f| f.value(key))
    }

    pub fn frozen_count(&self) -> usize {
        self.freezer.as_ref().map_or(0, Freezer::len)
    }

    pub fn freeze(&mut self, key: usize, plan: Watch, value: String) -> anyhow::Result<()> {
        let session = self.session.upgrade().context("Disconnected")?;
        ensure!(session.is_writable(), AccessError::ReadOnly);
        if self
            .freezer
            .as_ref()
            .is_some_and(|f| f.status().fatal.is_some())
            && let Some(old) = self.freezer.take()
        {
            old.stop();
        }
        let freezer = match &self.freezer {
            Some(f) => f,
            None => {
                let f = Freezer::new(session, Freezer::DEFAULT_INTERVAL)?;
                f.set_symbols(self.symbols.clone());
                self.freezer.insert(f)
            }
        };
        freezer.set(key, plan, value)?;
        self.freeze_error = None;
        self.pending.invalidate();
        self.last = None;
        Ok(())
    }

    pub fn unfreeze(&mut self, key: usize) {
        if let Some(freezer) = &self.freezer {
            freezer.remove(key);
        }
    }

    pub fn unfreeze_all(&mut self) {
        if let Some(freezer) = self.freezer.take() {
            freezer.stop();
        }
        self.freeze_error = None;
    }

    pub fn write_live(&mut self, key: usize, plan: &Watch, value: &str) -> anyhow::Result<()> {
        let session = self.session.upgrade().context("Disconnected")?;
        if let Some(freezer) = &self.freezer
            && freezer.contains(key)
        {
            freezer.set(key, plan.clone(), value.to_owned())?;
        } else {
            session.write_watch(plan, &self.symbols, value)?;
        }
        self.pending.invalidate();
        self.last = None;
        Ok(())
    }

    pub fn refresh(&mut self) {
        self.pending.invalidate();
        self.last = None;
    }

    pub fn reading(&self, index: usize) -> Option<&Reading> {
        self.items.get(&index)?.reading.as_ref()?.as_ref().ok()
    }

    pub fn value(&self, index: usize) -> Option<&str> {
        self.reading(index).map(|r| r.value.as_str())
    }

    pub fn editable(&self, index: usize) -> Option<&str> {
        self.reading(index).map(|r| r.editable.as_str())
    }

    pub fn status_text(&self, index: usize) -> Option<&'static str> {
        match self.items.get(&index)?.reading.as_ref() {
            None => Some("…"),
            Some(Err(_)) => Some(tr("Unavailable")),
            Some(Ok(_)) => None,
        }
    }

    pub fn revalidate(&mut self, table: &Table) {
        self.pending.invalidate();
        // A parent edit can invalidate multiple relative descendants.
        self.items
            .retain(|i, item| table.watch(*i).is_ok_and(|plan| plan == item.plan));
        if let Some(freezer) = &self.freezer {
            let valid: BTreeMap<usize, Watch> = table
                .entries
                .iter()
                .enumerate()
                .filter_map(|(i, entry)| table.watch(i).ok().map(|plan| (entry.key(), plan)))
                .collect();
            freezer.retain(|key, plan| valid.get(&key).is_some_and(|p| p == plan));
        }
    }

    pub fn tick(&mut self, ui: &Ui) {
        if let Some(freezer) = &self.freezer {
            let status = freezer.status();
            if let Some(fatal) = status.fatal {
                if let Some(old) = self.freezer.take() {
                    old.stop();
                }
                let err = crate::desktop::i18n::diagnostic(&fatal);
                self.freeze_error = Some(localized_format!(
                    "Freezing stopped. {err}",
                    "Blocco valori interrotto. {err}"
                ));
            } else if status.active > 0 {
                ui.ctx().request_repaint_after(INTERVAL);
            }
        }
        let Some(session) = self.session.upgrade() else {
            return;
        };
        if self.items.is_empty() {
            return;
        }
        if let Some(t) = self.last
            && t.elapsed() < INTERVAL
        {
            ui.ctx()
                .request_repaint_after(INTERVAL.saturating_sub(t.elapsed()));
            return;
        }
        let Some(result) = self.pending.poll(ui.ctx(), || {
            let plans: Vec<_> = self.items.values().map(|item| item.plan.clone()).collect();
            let symbols = self.symbols.clone();
            move || session.observe(&plans.iter().collect::<Vec<_>>(), &symbols)
        }) else {
            return;
        };
        match result {
            Ok(values) => {
                for (item, value) in self.items.values_mut().zip(values) {
                    item.reading = Some(value);
                }
                self.error = None;
                self.last = Some(Instant::now());
                ui.ctx().request_repaint_after(INTERVAL);
            }
            Err(err) => {
                self.items.clear();
                self.unfreeze_all();
                let err = crate::desktop::i18n::engine(&err);
                self.error = Some(localized_format!(
                    "Monitoring stopped. {err:#}",
                    "Monitoraggio interrotto. {err:#}"
                ));
            }
        }
    }

    pub fn status(&mut self, ui: &mut Ui) {
        if let Some(err) = &self.error {
            ui.colored_label(Color32::LIGHT_RED, err);
        } else if let Some(session) = self.session.upgrade() {
            let game = session.process();
            ui.colored_label(
                ACCENT,
                localized_format!(
                    "{} · PID {} · {} watched",
                    "{} · PID {} · {} in osservazione",
                    game.name,
                    game.pid,
                    self.items.len()
                ),
            );
            let frozen = self.frozen_count();
            if frozen > 0 {
                ui.colored_label(
                    AMBER,
                    localized_format!("{frozen} frozen", "{frozen} bloccati"),
                );
                if ui.small_button(tr("Unfreeze all")).clicked() {
                    self.unfreeze_all();
                }
            }
            if self.items.len() == LIMIT {
                ui.small(tr(
                    "Watch limit reached. Other entries are saved without monitoring.",
                ));
            }
            if (!self.items.is_empty() || frozen > 0) && ui.small_button(tr("Stop all")).clicked() {
                self.items.clear();
                self.unfreeze_all();
                self.pending.invalidate();
                self.last = None;
            }
        }
        if let Some(err) = &self.freeze_error {
            ui.colored_label(Color32::LIGHT_RED, err);
        }
    }

    fn toggle_button(&mut self, ui: &mut Ui, index: usize, address: Watch) -> bool {
        let watching = self.items.contains_key(&index);
        let label = if watching {
            tr("Stop watching")
        } else {
            tr("Watch value")
        };
        if !ui
            .add_enabled(
                watching || self.items.len() < LIMIT,
                egui::Button::new(label),
            )
            .on_disabled_hover_text(tr("Stop a watch to free a slot"))
            .clicked()
        {
            return false;
        }
        if watching {
            self.remove(index);
        } else {
            self.add(index, address);
        }
        true
    }

    pub fn request_edit(&mut self, key: usize) -> bool {
        if self.session.upgrade().is_some_and(|s| s.is_writable()) {
            self.focus_edit = Some(key);
            return true;
        }
        false
    }

    pub fn menu(&mut self, ui: &mut Ui, index: usize, key: usize, address: Watch) {
        let Some(session) = self.session.upgrade() else {
            return;
        };
        if session.is_writable() && ui.button(tr("Change value")).clicked() {
            self.request_edit(key);
            ui.close();
            return;
        }
        if self.toggle_button(ui, index, address.clone()) {
            ui.close();
            return;
        }
        let writable = session.is_writable();
        let frozen = self.is_frozen(key);
        let label = if frozen { tr("Unfreeze") } else { tr("Freeze") };
        let candidate = self.editable(index).map(str::to_owned);
        let enabled = writable && (frozen || candidate.is_some());
        let hint = if !writable {
            tr("Enable writes on the connected process first")
        } else {
            tr("Enter or watch a value first")
        };
        if ui
            .add_enabled(enabled, egui::Button::new(label))
            .on_disabled_hover_text(hint)
            .clicked()
        {
            if frozen {
                self.unfreeze(key);
            } else if let Some(val) = candidate {
                if let Err(err) = self.freeze(key, address, val) {
                    self.write_error = Some(crate::desktop::i18n::engine(&err));
                } else {
                    self.write_error = None;
                }
            }
            ui.close();
        }
    }

    pub fn bound(&self, name: &str) -> bool {
        self.symbols.contains_key(name)
    }

    pub fn connected(&self) -> bool {
        self.session.upgrade().is_some()
    }

    pub fn symbol_editor(&mut self, ui: &mut Ui, name: &str) {
        if self.symbol_input.0 != name {
            self.symbol_input = (name.into(), String::new());
        }
        let mut changed = false;
        if let Some(at) = self.symbols.get(name) {
            ui.horizontal(|ui| {
                if ui.button(tr("Unbind")).clicked() {
                    changed = true;
                }
                ui.monospace(format!("{name} = {at:X}"));
            });
            if changed {
                self.symbols.remove(name);
            }
        } else {
            ui.label(localized_format!(
                "Session symbol · {name}",
                "Simbolo di sessione · {name}"
            ));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.symbol_input.1)
                    .desired_width(156.).hint_text(tr("Hex base address")));
                let parsed = Address::parse(&self.symbol_input.1, Kind::U8, 1);
                if ui.add_enabled(parsed.is_ok(), egui::Button::new(tr("Bind")))
                    .on_hover_text(tr("Use this address for this symbol across the current table until disconnect"))
                    .clicked() && let Ok(address) = parsed {
                    self.symbols.insert(name.into(), address.location);
                    self.symbol_input.1.clear();
                    changed = true;
                }
            });
        }
        if changed {
            for item in self
                .items
                .values_mut()
                .filter(|item| item.plan.symbol() == Some(name))
            {
                item.reading = None;
            }
            if let Some(freezer) = &self.freezer {
                freezer.set_symbols(self.symbols.clone());
            }
            self.pending.invalidate();
            self.last = None;
            ui.ctx().request_repaint();
        }
    }

    pub fn controls(&mut self, ui: &mut Ui, index: usize, key: usize, address: Watch) {
        if let Some(session) = self.session.upgrade() {
            let symbol = address.symbol().map(str::to_owned);
            let writable = session.is_writable();
            let frozen = self.is_frozen(key);
            ui.horizontal(|ui| {
                self.toggle_button(ui, index, address.clone());
                if let Some(value) = self.value(index) {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(localized_format!(
                                "Live value    {value}",
                                "Valore attuale    {value}"
                            ))
                            .color(if frozen {
                                AMBER
                            } else {
                                ACCENT
                            }),
                        )
                        .truncate(),
                    )
                    .on_hover_text(value);
                }
            });
            let focus = self.focus_edit.take() == Some(key) && writable;
            if focus || self.edit_key != Some(key) {
                self.edit_key = Some(key);
                self.edit_value = self
                    .frozen_value(key)
                    .or_else(|| self.editable(index).map(str::to_owned))
                    .unwrap_or_default();
                self.write_error = None;
            }
            let disabled_hint = tr("Enable writes on the connected process first");
            ui.horizontal_wrapped(|ui| {
                let edit_id = ui.make_persistent_id(("live-value-edit", key));
                let input = ui
                    .add_enabled(
                        writable,
                        egui::TextEdit::singleline(&mut self.edit_value)
                            .id(edit_id)
                            .desired_width(108.)
                            .hint_text(tr("New value")),
                    )
                    .on_disabled_hover_text(disabled_hint);
                if focus {
                    input.scroll_to_me(Some(egui::Align::Center));
                    crate::desktop::focus_text(&input, &self.edit_value);
                }
                let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let can_write = writable && !self.edit_value.is_empty();
                let write_hint = if !writable {
                    disabled_hint
                } else {
                    tr("Enter a value first")
                };
                let write_btn = ui
                    .add_enabled(can_write, egui::Button::new(tr("Write")))
                    .on_disabled_hover_text(write_hint);
                if can_write && (write_btn.clicked() || enter) {
                    let val = self.edit_value.clone();
                    match self.write_live(key, &address, &val) {
                        Ok(()) => {
                            self.write_error = None;
                            ui.ctx().request_repaint();
                        }
                        Err(err) => self.write_error = Some(crate::desktop::i18n::engine(&err)),
                    }
                }
                let candidate = if !self.edit_value.is_empty() {
                    Some(self.edit_value.clone())
                } else {
                    self.editable(index).map(str::to_owned)
                };
                let freeze_label = if frozen { tr("Unfreeze") } else { tr("Freeze") };
                let freeze_hint = if !writable {
                    disabled_hint
                } else {
                    tr("Enter or watch a value first")
                };
                let freeze_btn = ui
                    .add_enabled(
                        writable && (frozen || candidate.is_some()),
                        egui::Button::new(freeze_label),
                    )
                    .on_disabled_hover_text(freeze_hint);
                if writable && freeze_btn.clicked() {
                    if frozen {
                        self.unfreeze(key);
                        self.write_error = None;
                        ui.ctx().request_repaint();
                    } else if let Some(val) = candidate {
                        if !self.contains(index) {
                            self.add(index, address.clone());
                        }
                        match self.freeze(key, address.clone(), val.clone()) {
                            Ok(()) => {
                                self.edit_value = val;
                                self.write_error = None;
                                ui.ctx().request_repaint();
                            }
                            Err(err) => {
                                self.write_error = Some(crate::desktop::i18n::engine(&err));
                            }
                        }
                    }
                }
            });
            if let Some(val) = self.frozen_value(key) {
                ui.colored_label(
                    AMBER,
                    localized_format!("Frozen    {val}", "Bloccato    {val}"),
                );
                if let Some(err) = self
                    .freezer
                    .as_ref()
                    .and_then(|f| f.status().errors.get(&key).cloned())
                {
                    ui.colored_label(Color32::LIGHT_RED, crate::desktop::i18n::diagnostic(&err));
                }
            }
            if let Some(err) = &self.write_error {
                ui.colored_label(Color32::LIGHT_RED, err);
            }
            if let Some(item) = self.items.get(&index) {
                match &item.reading {
                    Some(Ok(r)) => {
                        resolved_address(ui, r.location);
                    }
                    Some(Err(err)) => {
                        ui.colored_label(Color32::LIGHT_RED, crate::desktop::i18n::engine(err));
                    }
                    None => {
                        ui.spinner();
                    }
                }
            }
            if let Some(name) = symbol {
                self.symbol_editor(ui, &name);
            }
        } else {
            ui.small(tr(
                "Select a process in Scanner and click Use for table to watch this address.",
            ));
        }
    }
}

pub fn resolved_address(ui: &mut Ui, location: u64) {
    let hex = format!("{location:X}");
    if ui
        .link(localized_format!(
            "Resolved    {hex}",
            "Indirizzo risolto    {hex}"
        ))
        .on_hover_text(tr("Copy resolved address"))
        .clicked()
    {
        ui.ctx().copy_text(hex);
    }
}

pub struct Draft {
    name: String,
    hex: String,
    kind: Kind,
    units: usize,
    error: Option<String>,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            name: String::new(),
            hex: String::new(),
            kind: Kind::I32,
            units: 16,
            error: None,
        }
    }
}

pub enum Action {
    Cancel,
    Add(Record),
}

impl Draft {
    pub fn from_address(address: Address) -> Self {
        Self {
            hex: format!("{:X}", address.location),
            kind: address.kind,
            units: if address.kind.text() {
                address.units()
            } else {
                16
            },
            ..Default::default()
        }
    }

    pub fn draw(&mut self, ctx: &egui::Context) -> Option<Action> {
        let mut action = None;
        let modal = egui::Modal::new("manual-address".into()).show(ctx, |ui| {
            ui.set_width(360.);
            ui.heading(tr("Add address"));
            ui.colored_label(
                MUTED,
                tr("Absolute addresses can change when a game restarts."),
            );
            ui.label(tr("Description"));
            ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .hint_text(tr("Optional"))
                    .desired_width(f32::INFINITY),
            );
            ui.label(tr("Hexadecimal address"));
            ui.add(
                egui::TextEdit::singleline(&mut self.hex)
                    .hint_text(tr("e.g. 0x1234ABCD"))
                    .desired_width(f32::INFINITY),
            );
            crate::desktop::kind_picker(ui, "address-type", &mut self.kind, 208.);
            if self.kind.text() {
                let utf16 = self.kind == Kind::Utf16;
                ui.horizontal(|ui| {
                    ui.label(if utf16 {
                        tr("Length in UTF-16 units")
                    } else {
                        tr("Length in bytes")
                    });
                    ui.add(
                        egui::DragValue::new(&mut self.units)
                            .range(1..=if utf16 { 2048 } else { 4096 }),
                    );
                });
            }
            if let Some(error) = &self.error {
                ui.colored_label(Color32::LIGHT_RED, crate::desktop::i18n::diagnostic(error));
            }
            ui.horizontal(|ui| {
                if primary(ui, tr("Add to table")).clicked() {
                    match Address::parse(&self.hex, self.kind, self.units) {
                        Ok(address) => {
                            action = Some(Action::Add(Record::direct(self.name.clone(), address)))
                        }
                        Err(err) => self.error = Some(err.to_string()),
                    }
                }
                if ui.button(tr("Cancel")).clicked() {
                    action = Some(Action::Cancel);
                }
            });
        });
        if modal.should_close() && action.is_none() {
            Some(Action::Cancel)
        } else {
            action
        }
    }
}
