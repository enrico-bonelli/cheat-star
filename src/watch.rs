use crate::desktop::i18n::tr;
use crate::desktop::{ACCENT, MUTED, primary};
use cheat_star::{
    Address, Record, Table,
    scan::{Kind, Reading, Session, Watch},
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
    items: BTreeMap<usize, Item>,
    symbols: BTreeMap<String, u64>,
    symbol_input: (String, String),
    last: Option<Instant>,
    error: Option<String>,
}

impl Watches {
    pub fn bind(&mut self, session: Option<&Arc<Session>>) {
        let next = session.map(Arc::downgrade).unwrap_or_default();
        if !self.session.ptr_eq(&next) {
            *self = Self {
                session: next,
                ..Default::default()
            };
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
        if self.items.is_empty() {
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

    pub fn reading(&self, index: usize) -> Option<&Reading> {
        self.items.get(&index)?.reading.as_ref()?.as_ref().ok()
    }

    pub fn value(&self, index: usize) -> Option<&str> {
        self.reading(index).map(|r| r.value.as_str())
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
    }

    pub fn tick(&mut self, ui: &Ui) {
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
            if self.items.len() == LIMIT {
                ui.small(tr(
                    "Watch limit reached. Other entries are saved without monitoring.",
                ));
            }
            if !self.items.is_empty() && ui.small_button(tr("Stop all")).clicked() {
                self.items.clear();
                self.pending.invalidate();
                self.last = None;
            }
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

    pub fn menu(&mut self, ui: &mut Ui, index: usize, address: Watch) {
        if self.session.upgrade().is_some() && self.toggle_button(ui, index, address) {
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
            self.pending.invalidate();
            self.last = None;
            ui.ctx().request_repaint();
        }
    }

    pub fn controls(&mut self, ui: &mut Ui, index: usize, address: Watch) {
        if self.session.upgrade().is_some() {
            let symbol = address.symbol().map(str::to_owned);
            ui.horizontal(|ui| {
                self.toggle_button(ui, index, address);
                if let Some(value) = self.value(index) {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(localized_format!(
                                "Live value    {value}",
                                "Valore attuale    {value}"
                            ))
                            .color(ACCENT),
                        )
                        .truncate(),
                    )
                    .on_hover_text(value);
                }
            });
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
                            action = Some(Action::Add(Record {
                                address,
                                description: self.name.clone(),
                            }))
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
