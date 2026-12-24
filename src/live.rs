use super::{ACCENT, MUTED, panel, primary};
use crate::desktop::i18n::tr;
use cheat_star::{
    Entry,
    dom6::{Game, Monitor, Nation, RESOURCES},
};
use eframe::egui::{Color32, ComboBox, Panel, RichText, Ui};
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct Live {
    pub open: bool,
    games: Vec<Game>,
    selected: Option<Game>,
    monitor: Option<std::sync::Arc<Monitor>>,
    pending: super::sampling::Pending<Vec<Nation>>,
    players: Vec<Nation>,
    nation: Option<u16>,
    last_sample: Option<Instant>,
    error: Option<String>,
}

impl Live {
    pub fn toggle(&mut self) {
        if self.open {
            *self = Self::default();
        } else {
            self.open = true;
            self.refresh();
        }
    }

    fn refresh(&mut self) {
        self.error = None;
        self.games = Game::running().unwrap_or_else(|e| {
            self.error = Some(e.to_string());
            Vec::new()
        });
        if !self.games.iter().any(|g| Some(*g) == self.selected) {
            self.selected = self.games.first().copied();
        }
    }

    fn disconnect(&mut self) {
        self.pending.invalidate();
        self.monitor = None;
        self.players.clear();
        self.nation = None;
        self.last_sample = None;
    }

    fn update(&mut self, ui: &Ui) {
        let Some(monitor) = &self.monitor else { return };
        if let Some(previous) = self.last_sample
            && previous.elapsed() < INTERVAL
        {
            ui.ctx()
                .request_repaint_after(INTERVAL.saturating_sub(previous.elapsed()));
            return;
        }
        let Some(result) = self.pending.poll(ui.ctx(), || {
            let monitor = monitor.clone();
            move || monitor.sample()
        }) else {
            return;
        };
        match result {
            Ok(players) => {
                self.players = players;
                if self.current().is_none() {
                    self.nation = self.players.first().map(|p| p.id);
                }
                self.last_sample = Some(Instant::now());
                ui.ctx().request_repaint_after(INTERVAL);
            }
            Err(err) => {
                self.disconnect();
                self.refresh();
                self.error = Some(localized_format!(
                    "Read stopped. Game closed or no longer accessible ({err}).",
                    "Lettura interrotta. Gioco chiuso o non più accessibile ({err})."
                ));
            }
        }
    }

    pub fn connected(&self, process: &cheat_star::scan::Process) -> bool {
        self.selected.is_some_and(|game| game.same_process(process))
            && self.monitor.is_some()
            && self.current().is_some()
    }

    pub fn label(&self, address: u64) -> Option<&str> {
        self.monitor.as_ref()?.resource_at(self.current()?, address)
    }

    pub fn resource(&self, entry: &Entry) -> Option<(i32, u64)> {
        let nation = self.current()?;
        let value = live_value(Some(nation), entry)?;
        let at = self
            .monitor
            .as_ref()?
            .resource_location(nation, &entry.address.value)?;
        Some((value, at))
    }

    pub fn current(&self) -> Option<&Nation> {
        self.players.iter().find(|p| Some(p.id) == self.nation)
    }

    pub fn draw(&mut self, ui: &mut Ui) {
        if !self.open {
            return;
        }
        self.update(ui);
        Panel::top("dom6-live")
            .resizable(false)
            .frame(panel())
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong("Dominions 6.40");
                    ui.colored_label(ACCENT, tr("Read only"));
                    if self.monitor.is_some() {
                        if let Some(game) = self.selected {
                            ui.small(format!("PID {}", game.pid));
                        }
                        ComboBox::from_id_salt("nation")
                            .selected_text(self.nation.map_or_else(
                                || tr("No human nation").into(),
                                |n| localized_format!("Nation {n}", "Nazione {n}"),
                            ))
                            .show_ui(ui, |ui| {
                                for player in &self.players {
                                    ui.selectable_value(
                                        &mut self.nation,
                                        Some(player.id),
                                        localized_format!("Nation {}", "Nazione {}", player.id),
                                    );
                                }
                            });
                        if ui.button(tr("Disconnect")).clicked() {
                            self.disconnect();
                            self.refresh();
                        }
                    } else {
                        if let Some(game) = self.selected {
                            ComboBox::from_id_salt("dom6-pid")
                                .selected_text(format!("PID {}", game.pid))
                                .show_ui(ui, |ui| {
                                    for g in &self.games {
                                        ui.selectable_value(
                                            &mut self.selected,
                                            Some(*g),
                                            format!("PID {}", g.pid),
                                        );
                                    }
                                });
                            if primary(ui, tr("Connect")).clicked() {
                                self.error = None;
                                match self.selected.unwrap().connect() {
                                    Ok(monitor) => {
                                        self.monitor = Some(monitor.into());
                                        self.update(ui);
                                    }
                                    Err(err) => self.error = Some(format!("{err:#}")),
                                }
                            }
                        } else {
                            ui.label(tr("Start the native Linux game, then refresh."));
                        }
                        if ui.button(tr("Refresh")).clicked() {
                            self.refresh();
                        }
                    }
                });
                if let Some(err) = &self.error {
                    ui.colored_label(Color32::LIGHT_RED, crate::desktop::i18n::diagnostic(err));
                }
                if let Some(nation) = self.current() {
                    ui.columns(4, |cols| {
                        for ((col, name), value) in
                            cols.iter_mut().zip(RESOURCES).zip(nation.values)
                        {
                            col.horizontal(|ui| {
                                ui.colored_label(MUTED, tr(name));
                                ui.label(
                                    RichText::new(value.to_string())
                                        .monospace()
                                        .size(15.)
                                        .strong(),
                                );
                            });
                        }
                    });
                } else if self.monitor.is_some() {
                    ui.weak(tr("Waiting for a game with a human player…"));
                }
            });
    }
}

pub(super) fn live_value(nation: Option<&Nation>, entry: &Entry) -> Option<i32> {
    if entry.kind != "4 Bytes" || !entry.offsets.is_empty() || entry.script.is_some() {
        return None;
    }
    nation?.value_for(&entry.address.value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cheat_star::Table;

    #[test]
    fn only_direct_four_byte_records_resolve() {
        let mut table = Table::parse(include_str!("../examples/tour.CT").into()).unwrap();
        let entry = &mut table.entries[1];
        entry.address.value = "dp6_nation+F08".into();
        let nation = Nation {
            id: 5,
            values: [60, 7, 8, 9],
        };
        assert_eq!(live_value(Some(&nation), entry), Some(8));
        assert_eq!(live_value(None, entry), None);
        entry.offsets.push("4".into());
        assert_eq!(live_value(Some(&nation), entry), None);
    }

    #[test]
    fn closing_panel_clears_all_live_data() {
        let mut view = Live {
            open: true,
            players: vec![Nation {
                id: 1,
                values: [1, 2, 3, 4],
            }],
            nation: Some(1),
            ..Default::default()
        };
        assert!(view.current().is_some());
        view.toggle();
        assert!(view.current().is_none());
    }
}
