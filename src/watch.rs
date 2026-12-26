use crate::desktop::i18n::tr;
use crate::desktop::{ACCENT, AMBER, MUTED, primary};
use anyhow::{Context, ensure};
use cheat_star::{
    Address, Packed, Table, TableRecord,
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
    automatic: bool,
    reading: Option<anyhow::Result<Reading>>,
}

#[derive(Default)]
pub struct Watches {
    pending: super::sampling::Pending<Vec<anyhow::Result<Reading>>>,
    session: Weak<Session>,
    process: Option<Process>,
    items: BTreeMap<usize, Item>,
    /// Rows on screen, sampled without being asked for.
    seen: BTreeMap<usize, Item>,
    freezer: Option<Arc<Freezer>>,
    freeze_error: Option<String>,
    edit_key: Option<usize>,
    edit_value: String,
    write_error: Option<String>,
    // Manual bindings are independent of symbols published by a running script.
    symbols: BTreeMap<String, u64>,
    script_symbols: BTreeMap<String, u64>,
    symbol_input: (String, String),
    last: Option<Instant>,
    error: Option<String>,
}

pub enum MenuRequest {
    Edit(usize),
    Freeze(usize),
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
                    automatic: false,
                    reading: None,
                },
            );
            self.pending.invalidate();
            self.last = None;
        }
    }

    /// Follow the rows on screen, so that a table shows its values at once.
    pub fn show(&mut self, ctx: &egui::Context, table: &Table, rows: &[usize]) {
        if !self.connected() {
            self.seen.clear();
            return;
        }
        let mut old = std::mem::take(&mut self.seen);
        let mut changed = false;
        for &index in rows {
            if self.items.contains_key(&index) {
                continue;
            }
            let Ok(plan) = table.watch(index) else {
                continue;
            };
            let item = old.remove(&index).filter(|item| item.plan == plan);
            changed |= item.is_none();
            let item = item.unwrap_or(Item {
                plan,
                automatic: true,
                reading: None,
            });
            self.seen.insert(index, item);
        }
        if changed || !old.is_empty() {
            self.pending.invalidate();
        }
        if changed {
            self.last = None;
            ctx.request_repaint();
        }
    }

    /// Only newly published names start watches. A timer changing a value or
    /// another binding must not restart a watch stopped by the user.
    pub fn sync_script_symbols(&mut self, table: &Table, published: &BTreeMap<String, u64>) {
        if self.script_symbols == *published {
            return;
        }
        let previous = &self.script_symbols;
        self.items.retain(|_, item| {
            let Some(name) = item.plan.symbol() else {
                return true;
            };
            if self.symbols.contains_key(name) {
                return true;
            }
            if previous.get(name) != published.get(name) {
                item.reading = None;
            }
            !item.automatic || published.contains_key(name)
        });
        if published.keys().any(|name| !previous.contains_key(name)) {
            for (index, entry) in table.entries.iter().enumerate() {
                if self.items.len() >= LIMIT {
                    break;
                }
                if entry.script.is_some() || self.items.contains_key(&index) {
                    continue;
                }
                if let Ok(plan) = table.watch(index)
                    && let Some(name) = plan.symbol()
                    && published.contains_key(name)
                    && !previous.contains_key(name)
                    && !self.symbols.contains_key(name)
                {
                    self.items.insert(
                        index,
                        Item {
                            plan,
                            automatic: true,
                            reading: None,
                        },
                    );
                }
            }
        }
        self.script_symbols.clone_from(published);
        if let Some(freezer) = &self.freezer {
            freezer.set_symbols(self.effective_symbols());
        }
        self.refresh();
    }

    // Explicit manual bindings take priority over symbols published by scripts.
    fn display_symbols(
        script: &BTreeMap<String, u64>,
        manual: &BTreeMap<String, u64>,
    ) -> BTreeMap<String, u64> {
        let mut symbols = script.clone();
        symbols.extend(manual.iter().map(|(name, &value)| (name.clone(), value)));
        symbols
    }

    /// Symbols bound by the user, which outrank those of scripts.
    pub fn manual_symbols(&self) -> &BTreeMap<String, u64> {
        &self.symbols
    }

    pub fn effective_symbols(&self) -> BTreeMap<String, u64> {
        Self::display_symbols(&self.script_symbols, &self.symbols)
    }

    pub fn ensure_freezer(&mut self) -> Option<Arc<Freezer>> {
        let session = self.session.upgrade()?;
        if !session.is_writable() {
            return None;
        }
        if self
            .freezer
            .as_ref()
            .is_some_and(|f| f.status().fatal.is_some())
            && let Some(old) = self.freezer.take()
        {
            old.stop();
        }
        let effective = self.effective_symbols();
        match &self.freezer {
            Some(f) => Some(Arc::clone(f)),
            None => {
                let f = Arc::new(Freezer::new(session, Freezer::DEFAULT_INTERVAL).ok()?);
                f.set_symbols(effective);
                Some(Arc::clone(self.freezer.insert(f)))
            }
        }
    }

    #[cfg(test)]
    pub fn script_bound(&self, plan: &Watch) -> bool {
        plan.symbol().is_some_and(|name| {
            self.script_symbols.contains_key(name) && !self.symbols.contains_key(name)
        })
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

    pub fn memory_target(&self, table: &Table, index: usize) -> Option<(u64, Kind)> {
        self.session.upgrade()?;
        let entry = &table.entries[index];
        if let Some(reading) = self.reading(index) {
            return Some((reading.location, table.watch(index).ok()?.kind));
        }
        entry
            .direct_address()
            .map(|addr| (addr.location, addr.kind))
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
        self.freezer.as_deref().map_or(0, Freezer::len)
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
        let effective = self.effective_symbols();
        let freezer = match &self.freezer {
            Some(f) => f,
            None => {
                let f = Arc::new(Freezer::new(session, Freezer::DEFAULT_INTERVAL)?);
                f.set_symbols(effective);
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
            let symbols = self.effective_symbols();
            session.write_watch(plan, &symbols, value)?;
        }
        self.pending.invalidate();
        self.last = None;
        Ok(())
    }

    pub fn refresh(&mut self) {
        self.pending.invalidate();
        self.last = None;
    }

    fn sample(&self, index: usize) -> Option<&Option<anyhow::Result<Reading>>> {
        let item = self.items.get(&index).or_else(|| self.seen.get(&index))?;
        Some(&item.reading)
    }

    /// Why the value of a row cannot be read.
    pub fn failure(&self, index: usize) -> Option<String> {
        let err = self.sample(index)?.as_ref()?.as_ref().err()?;
        Some(crate::desktop::i18n::engine(err))
    }

    pub fn reading(&self, index: usize) -> Option<&Reading> {
        self.sample(index)?.as_ref()?.as_ref().ok()
    }

    pub fn value(&self, index: usize) -> Option<&str> {
        self.reading(index).map(|r| r.value.as_str())
    }

    pub fn editable(&self, index: usize) -> Option<&str> {
        self.reading(index).map(|r| r.editable.as_str())
    }

    pub fn status_text(&self, index: usize) -> Option<&'static str> {
        match self.sample(index)?.as_ref() {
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
        if self.items.is_empty() && self.seen.is_empty() {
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
            let items = self.items.values().chain(self.seen.values());
            let plans: Vec<_> = items.map(|item| item.plan.clone()).collect();
            let symbols = Self::display_symbols(&self.script_symbols, &self.symbols);
            move || session.observe(&plans.iter().collect::<Vec<_>>(), &symbols)
        }) else {
            return;
        };
        match result {
            Ok(values) => {
                let items = self.items.values_mut().chain(self.seen.values_mut());
                for (item, value) in items.zip(values) {
                    item.reading = Some(value);
                }
                self.error = None;
                self.last = Some(Instant::now());
                ui.ctx().request_repaint_after(INTERVAL);
            }
            Err(err) => {
                self.items.clear();
                self.seen.clear();
                self.last = Some(Instant::now());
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

    pub fn sample_editable_now(&self, plan: &Watch) -> Option<String> {
        self.read_now(plan).ok()
    }

    /// Read a value that can be written back, or say why that is impossible.
    pub fn read_now(&self, plan: &Watch) -> anyhow::Result<String> {
        let session = self.session.upgrade().context("Disconnected")?;
        let symbols = self.effective_symbols();
        let reading = session.observe(&[plan], &symbols)?.pop();
        Ok(reading.context("Disconnected")??.editable)
    }

    pub fn menu(
        &mut self,
        ui: &mut Ui,
        index: usize,
        key: usize,
        address: Watch,
    ) -> Option<MenuRequest> {
        let session = self.session.upgrade()?;
        let writable = session.is_writable();
        if ui.button(tr("Change value")).clicked() {
            ui.close();
            return Some(MenuRequest::Edit(key));
        }
        if self.toggle_button(ui, index, address.clone()) {
            ui.close();
            return None;
        }
        let frozen = self.is_frozen(key);
        let label = if frozen {
            tr("Unfreeze")
        } else {
            tr("Freeze value")
        };
        let candidate = self.editable(index).map(str::to_owned);
        let enabled = !writable || frozen || candidate.is_some();
        let hint = tr("Enter or watch a value first");
        if ui
            .add_enabled(enabled, egui::Button::new(label))
            .on_disabled_hover_text(hint)
            .clicked()
        {
            ui.close();
            if !writable {
                return Some(MenuRequest::Freeze(key));
            }
            if frozen {
                self.unfreeze(key);
            } else if let Some(val) = candidate {
                if let Err(err) = self.freeze(key, address, val) {
                    self.write_error = Some(crate::desktop::i18n::engine(&err));
                } else {
                    self.write_error = None;
                }
            }
        }
        None
    }

    pub fn bound(&self, name: &str) -> bool {
        self.symbols.contains_key(name) || self.script_symbols.contains_key(name)
    }

    pub fn connected(&self) -> bool {
        self.session.upgrade().is_some()
    }

    pub fn writable(&self) -> bool {
        self.session.upgrade().is_some_and(|s| s.is_writable())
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
            if let Some(at) = self.script_symbols.get(name) {
                ui.monospace(localized_format!(
                    "Script · {name} = {at:X}",
                    "Script · {name} = {at:X}"
                ));
            }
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
                item.automatic = false;
            }
            if let Some(freezer) = &self.freezer {
                freezer.set_symbols(self.effective_symbols());
            }
            self.pending.invalidate();
            self.last = None;
            ui.ctx().request_repaint();
        }
    }

    fn reading_details(&self, ui: &mut Ui, index: usize) {
        if let Some(reading) = self.sample(index) {
            match reading {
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
    }

    pub fn controls(
        &mut self,
        ui: &mut Ui,
        index: usize,
        key: usize,
        address: Watch,
        dropdown: Option<&cheat_star::DropDownList>,
    ) -> Option<MenuRequest> {
        let mut consent_req = None;
        if let Some(session) = self.session.upgrade() {
            let symbol = address.symbol().map(str::to_owned);
            let writable = session.is_writable();
            let frozen = self.is_frozen(key);
            ui.horizontal(|ui| {
                self.toggle_button(ui, index, address.clone());
                if let Some(value) = self.value(index) {
                    let shown = dropdown
                        .filter(|dd| dd.display_as_item)
                        .and_then(|dd| dd.format_value(value))
                        .unwrap_or_else(|| value.to_owned());
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(localized_format!(
                                "Live value    {shown}",
                                "Valore attuale    {shown}"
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
            if self.edit_key != Some(key) {
                self.edit_key = Some(key);
                self.edit_value = self
                    .frozen_value(key)
                    .or_else(|| self.editable(index).map(str::to_owned))
                    .unwrap_or_default();
                self.write_error = None;
            }
            let disabled_hint = tr("Enable writes on the connected process first");
            let read_only_dropdown = dropdown.is_some_and(|dd| dd.read_only);
            if let Some(dd) = dropdown {
                let current_raw = self.editable(index).unwrap_or(self.edit_value.as_str());
                let selected_label = dd
                    .match_item(current_raw)
                    .map(|item| {
                        if dd.description_only {
                            item.label.clone()
                        } else {
                            format!("{}: {}", item.value, item.label)
                        }
                    })
                    .unwrap_or_else(|| {
                        if current_raw.is_empty() {
                            tr("Select option").into()
                        } else {
                            current_raw.to_owned()
                        }
                    });
                let mut picked: Option<String> = None;
                ui.horizontal(|ui| {
                    ui.label(tr("Preset"));
                    egui::ComboBox::from_id_salt(("dropdown-picker", key))
                        .width((ui.available_width() - 60.).clamp(120., 260.))
                        .selected_text(selected_label)
                        .show_ui(ui, |ui| {
                            for item in &dd.items {
                                if item.value == "*" {
                                    continue;
                                }
                                let text = if dd.description_only {
                                    item.label.clone()
                                } else {
                                    format!("{}: {}", item.value, item.label)
                                };
                                let is_cur = item.value.eq_ignore_ascii_case(current_raw.trim());
                                if ui.selectable_label(is_cur, text).clicked() {
                                    picked = Some(item.value.clone());
                                }
                            }
                        });
                });
                if let Some(val) = picked {
                    self.edit_value = val.clone();
                    if writable {
                        match self.write_live(key, &address, &val) {
                            Ok(()) => {
                                self.write_error = None;
                                ui.ctx().request_repaint();
                            }
                            Err(err) => self.write_error = Some(crate::desktop::i18n::engine(&err)),
                        }
                    } else {
                        consent_req = Some(MenuRequest::Edit(key));
                    }
                }
            }
            ui.horizontal_wrapped(|ui| {
                let edit_id = ui.make_persistent_id(("live-value-edit", key));
                let text_editable = writable && !read_only_dropdown;
                let input = ui
                    .add_enabled(
                        text_editable,
                        egui::TextEdit::singleline(&mut self.edit_value)
                            .id(edit_id)
                            .desired_width(108.)
                            .hint_text(tr("New value")),
                    )
                    .on_disabled_hover_text(if !writable {
                        disabled_hint
                    } else {
                        tr("Choose a value from the dropdown list")
                    });
                let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let can_write = text_editable && !self.edit_value.is_empty();
                let write_hint = if !writable {
                    disabled_hint
                } else if read_only_dropdown {
                    tr("Choose a value from the dropdown list")
                } else {
                    tr("Enter a value first")
                };
                if !read_only_dropdown {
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
            self.reading_details(ui, index);
            if let Some(name) = symbol {
                self.symbol_editor(ui, &name);
            }
        } else {
            ui.small(tr("Select a process in Scanner to watch this address."));
        }
        consent_req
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
    packed: Option<Packed>,
    pointer: bool,
    steps: Vec<String>,
    error: Option<String>,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            name: String::new(),
            hex: String::new(),
            kind: Kind::I32,
            units: 16,
            packed: None,
            pointer: false,
            steps: Vec::new(),
            error: None,
        }
    }
}

pub enum Action {
    Cancel,
    Add(TableRecord),
}

impl Draft {
    pub fn with_kind(kind: Kind, units: usize) -> Self {
        let units = if kind.text() {
            units.clamp(1, if kind == Kind::Utf16 { 2048 } else { 4096 })
        } else {
            16
        };
        Self {
            kind,
            units,
            ..Default::default()
        }
    }

    pub fn from_address(address: Address) -> Self {
        let units = if address.kind.text() {
            let u = address.units();
            if u == 0 {
                16
            } else {
                u.clamp(
                    1,
                    if address.kind == Kind::Utf16 {
                        2048
                    } else {
                        4096
                    },
                )
            }
        } else {
            16
        };
        Self {
            hex: format!("{:X}", address.location),
            kind: address.kind,
            units,
            ..Default::default()
        }
    }

    fn build_record(&self) -> anyhow::Result<TableRecord> {
        let expr = self.hex.trim();
        ensure!(!expr.is_empty(), "Enter an address");
        let offsets: Vec<String> = if self.pointer {
            ensure!(!self.steps.is_empty(), "Add at least one pointer offset");
            self.steps.iter().rev().cloned().collect()
        } else {
            Vec::new()
        };
        let (address, packed) = if let Some(p) = self.packed {
            let bytes = p.byte_count()?;
            (
                Address {
                    location: 1,
                    kind: Kind::U8,
                    bytes,
                },
                Some(p),
            )
        } else {
            let bytes = if self.kind.text() {
                let mult = if self.kind == Kind::Utf16 { 2 } else { 1 };
                self.units.saturating_mul(mult)
            } else {
                self.kind.width()
            };
            (
                Address {
                    location: 1,
                    kind: self.kind,
                    bytes,
                },
                None,
            )
        };
        if !self.pointer
            && let Ok(parsed) = Address::parse(
                expr,
                address.kind,
                if address.kind.text() { self.units } else { 1 },
            )
        {
            return Ok(TableRecord {
                description: self.name.clone(),
                address: if packed.is_some() {
                    Address {
                        location: parsed.location,
                        kind: Kind::U8,
                        bytes: address.bytes,
                    }
                } else {
                    parsed
                },
                base: None,
                offsets: Vec::new(),
                packed,
            });
        }
        // Expression / module / symbol / pointer record: validate via temporary table.
        let record = TableRecord {
            description: self.name.clone(),
            address,
            base: Some(expr.to_owned()),
            offsets,
            packed,
        };
        let mut check = Table::empty();
        check.append(vec![record.clone()])?;
        Ok(record)
    }

    pub fn draw(&mut self, ctx: &egui::Context) -> Option<Action> {
        let mut action = None;
        let modal = egui::Modal::new("manual-address".into()).show(ctx, |ui| {
            ui.set_width(400.);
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
            ui.label(if self.pointer {
                tr("Base address")
            } else {
                tr("Hexadecimal address")
            });
            ui.add(
                egui::TextEdit::singleline(&mut self.hex)
                    .font(egui::TextStyle::Monospace)
                    .hint_text(if self.pointer {
                        tr("Hex address, module or symbol")
                    } else {
                        tr("e.g. 0x1234ABCD")
                    })
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal_wrapped(|ui| {
                let mut is_std = self.packed.is_none();
                let mut is_aob = matches!(self.packed, Some(Packed::Bytes { .. }));
                let mut is_bin = matches!(self.packed, Some(Packed::Bits { .. }));
                if ui.selectable_label(is_std, tr("Standard")).clicked() {
                    self.packed = None;
                    is_std = true;
                }
                if ui.selectable_label(is_aob, tr("Array of byte")).clicked() {
                    self.packed = Some(Packed::Bytes { size: 4, hex: true });
                    is_aob = true;
                }
                if ui.selectable_label(is_bin, tr("Binary")).clicked() {
                    self.packed = Some(Packed::Bits {
                        start: 0,
                        size: 1,
                        binary: true,
                    });
                    is_bin = true;
                }
                let _ = (is_std, is_aob, is_bin);
            });
            match &mut self.packed {
                None => {
                    crate::desktop::kind_picker(ui, "address-type", &mut self.kind, 208.);
                    if self.kind.text() {
                        let utf16 = self.kind == Kind::Utf16;
                        let max = if utf16 { 2048 } else { 4096 };
                        self.units = self.units.clamp(1, max);
                        ui.horizontal(|ui| {
                            ui.label(if utf16 {
                                tr("Length in UTF-16 units")
                            } else {
                                tr("Length in bytes")
                            });
                            ui.add(egui::DragValue::new(&mut self.units).range(1..=max));
                        });
                    }
                }
                Some(Packed::Bytes { size, hex }) => {
                    ui.horizontal(|ui| {
                        ui.label(tr("Length in bytes"));
                        *size = (*size).clamp(1, 4096);
                        ui.add(egui::DragValue::new(size).range(1..=4096));
                        ui.checkbox(hex, tr("Hex"));
                    });
                }
                Some(Packed::Bits {
                    start,
                    size,
                    binary,
                }) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(tr("Start bit"));
                        *start = (*start).min(7);
                        ui.add(egui::DragValue::new(start).range(0..=7));
                        ui.label(tr("Bit length"));
                        *size = (*size).clamp(1, 64);
                        ui.add(egui::DragValue::new(size).range(1..=64));
                        ui.checkbox(binary, tr("Show as binary"));
                    });
                }
            }
            if ui.checkbox(&mut self.pointer, tr("Pointer")).changed()
                && self.pointer
                && self.steps.is_empty()
            {
                self.steps.push("0".into());
            }
            if self.pointer {
                ui.horizontal(|ui| {
                    ui.strong(tr("Pointer chain"));
                    if ui
                        .add_enabled(self.steps.len() < 32, egui::Button::new(tr("Add offset")))
                        .clicked()
                    {
                        self.steps.push("0".into());
                    }
                });
                let mut remove_idx = None;
                let can_remove = self.steps.len() > 1;
                egui::ScrollArea::vertical()
                    .max_height(110.)
                    .show(ui, |ui| {
                        for (i, step) in self.steps.iter_mut().enumerate() {
                            ui.push_id(("draft-step", i), |ui| {
                                ui.horizontal(|ui| {
                                    ui.monospace(format!("{:2}", i + 1));
                                    ui.add(
                                        egui::TextEdit::singleline(step)
                                            .font(egui::TextStyle::Monospace)
                                            .desired_width(180.)
                                            .hint_text(tr("e.g. 20, -10 or stride*2")),
                                    );
                                    if can_remove && ui.button(tr("Remove")).clicked() {
                                        remove_idx = Some(i);
                                    }
                                });
                            });
                        }
                    });
                if let Some(i) = remove_idx {
                    self.steps.remove(i);
                }
            }
            if let Some(error) = &self.error {
                ui.colored_label(Color32::LIGHT_RED, crate::desktop::i18n::diagnostic(error));
            }
            ui.horizontal(|ui| {
                if primary(ui, tr("Add to table")).clicked() {
                    match self.build_record() {
                        Ok(record) => action = Some(Action::Add(record)),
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

#[cfg(test)]
mod tests {
    use super::*;
    use cheat_star::scan::MemoryImage;

    fn sample(watches: &mut Watches, image: &MemoryImage) {
        let bindings = Watches::display_symbols(&watches.script_symbols, &watches.symbols);
        let plans: Vec<_> = watches.items.values().map(|item| &item.plan).collect();
        let readings = image.observe(&plans, &bindings);
        for (item, reading) in watches.items.values_mut().zip(readings) {
            item.reading = Some(reading);
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn script_reports_drive_read_only_display_and_consent_cleanup() {
        use crate::desktop::Editor;
        use cheat_star::scan::Launched;
        use std::{process::Command, thread};
        let child = Launched::spawn(Command::new("sleep").arg("15")).unwrap();
        let session = Arc::new(child.attach_writable().unwrap());
        let table = Table::parse(r#"<CheatTable><CheatEntries>
            <CheatEntry><ID>1</ID><VariableType>Auto Assembler Script</VariableType>
            <AssemblerScript><![CDATA[{$lua}
[ENABLE]
registerSymbol('ExampleBase', 0x1000)
[DISABLE]
unregisterSymbol('ExampleBase')
]]></AssemblerScript></CheatEntry>
            <CheatEntry><ID>2</ID><VariableType>2 Bytes</VariableType><Address>exampleBase+2</Address></CheatEntry>
        </CheatEntries></CheatTable>"#.into()).unwrap();
        let ctx = egui::Context::default();
        let mut doc = Editor::new(table, None);
        doc.scripts.bind(Some(&session));
        doc.scripts.set_allow_scripts(true);
        let toggle = |doc: &mut Editor| {
            doc.scripts.toggle(&ctx, &doc.table, 0).unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            while doc.scripts.busy() {
                assert!(Instant::now() < deadline);
                doc.poll_scripts(&ctx);
                thread::sleep(Duration::from_millis(3));
            }
            assert_eq!(doc.scripts.error(doc.table.entries[0].key()), None);
        };
        // Feed the GUI sampler a synthetic image only. No process data is read.
        let image = MemoryImage::parse(
            br#"{"pointer_size":8,"segments":[{"address":"1000","bytes":"00002A00"}]}"#,
        )
        .unwrap();
        toggle(&mut doc);
        assert!(doc.watches.script_bound(&doc.table.watch(1).unwrap()));
        sample(&mut doc.watches, &image);
        assert_eq!(doc.watches.value(1), Some("42"));
        toggle(&mut doc);
        assert!(!doc.watches.contains(1));
        toggle(&mut doc);
        assert!(doc.watches.contains(1));
        doc.scripts.set_allow_scripts(false);
        doc.poll_scripts(&ctx);
        assert!(!doc.watches.contains(1));
        assert!(!doc.table.changed());
    }

    #[test]
    fn published_symbols_display_generic_table_rows_and_expire() {
        let table = Table::parse(r#"<CheatTable><CheatEntries>
            <CheatEntry><VariableType>4 Bytes</VariableType><Address>Inventory</Address></CheatEntry>
            <CheatEntry><VariableType>4 Bytes</VariableType><Address>inventory+BC</Address></CheatEntry>
            <CheatEntry><VariableType>2 Bytes</VariableType><Address>Levels+A</Address></CheatEntry>
            <CheatEntry><VariableType>4 Bytes</VariableType><Address>unrelated</Address></CheatEntry>
            <CheatEntry><VariableType>4 Bytes</VariableType><Address>"inventory"+4</Address></CheatEntry>
        </CheatEntries></CheatTable>"#.into()).unwrap();
        let image = MemoryImage::parse(
            br#"{"pointer_size":8,"segments":[
            {"address":"1000","bytes":"2A000000"},
            {"address":"10BC","bytes":"43000000"},
            {"address":"200A","bytes":"0700"},
            {"address":"3000","bytes":"99000000"}]}"#,
        )
        .unwrap();
        let mut watches = Watches::default();
        let mut published = BTreeMap::from([
            ("inventory".to_owned(), 0x1000),
            ("levels".to_owned(), 0x2000),
        ]);
        watches.sync_script_symbols(&table, &published);
        assert_eq!(watches.items.len(), 3);
        sample(&mut watches, &image);
        assert_eq!(watches.value(0), Some("42"));
        assert_eq!(watches.value(1), Some("67"));
        assert_eq!(watches.value(2), Some("7"));
        assert!(watches.symbols.is_empty());
        watches.remove(1);
        published.insert("inventory".to_owned(), 0x3000);
        watches.sync_script_symbols(&table, &published);
        assert!(!watches.contains(1));
        assert_eq!(watches.value(0), None);
        assert_eq!(watches.value(2), Some("7"));
        sample(&mut watches, &image);
        assert_eq!(watches.value(0), Some("153"));
        published.remove("levels");
        watches.sync_script_symbols(&table, &published);
        assert!(!watches.contains(2));
        watches.sync_script_symbols(&table, &BTreeMap::new());
        assert!(watches.items.is_empty());
        assert!(!table.changed());
    }

    #[test]
    fn script_watches_respect_shared_limit_and_stop_all() {
        let row =
            "<CheatEntry><VariableType>4 Bytes</VariableType><Address>item</Address></CheatEntry>";
        let table = Table::parse(format!(
            "<CheatTable><CheatEntries>{}</CheatEntries></CheatTable>",
            row.repeat(LIMIT + 1)
        ))
        .unwrap();
        let mut watches = Watches::default();
        let mut published = BTreeMap::from([("item".to_owned(), 0x1000)]);
        watches.sync_script_symbols(&table, &published);
        assert_eq!(watches.items.len(), LIMIT);
        watches.items.clear();
        published.insert("another".to_owned(), 0x2000);
        watches.sync_script_symbols(&table, &published);
        assert!(watches.items.is_empty());
    }

    #[test]
    fn manual_watches_and_bindings_survive_script_changes() {
        let table = Table::parse(
            r#"<CheatTable><CheatEntries>
            <CheatEntry><VariableType>4 Bytes</VariableType><Address>counter</Address></CheatEntry>
        </CheatEntries></CheatTable>"#
                .into(),
        )
        .unwrap();
        let mut watches = Watches::default();
        watches.items.insert(
            0,
            Item {
                plan: table.watch(0).unwrap(),
                automatic: false,
                reading: None,
            },
        );
        watches.symbols.insert("counter".to_owned(), 0x2000);
        watches.sync_script_symbols(&table, &BTreeMap::from([("counter".to_owned(), 0x1000)]));
        let image = MemoryImage::parse(
            br#"{"pointer_size":8,"segments":[
            {"address":"1000","bytes":"01000000"},{"address":"2000","bytes":"02000000"}]}"#,
        )
        .unwrap();
        sample(&mut watches, &image);
        assert_eq!(watches.value(0), Some("2"));
        watches.sync_script_symbols(&table, &BTreeMap::new());
        assert_eq!(watches.value(0), Some("2"));
        assert!(watches.bound("counter"));
    }
}
