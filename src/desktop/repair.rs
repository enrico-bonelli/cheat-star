//! The warning about scripts made for another game version, and the window
//! that proposes new addresses for them.
use super::{ACCENT, AMBER, Editor, MUTED, i18n, i18n::tr, primary, scripts::Refused};
use cheat_star::{
    Table,
    compat::repair::{
        Certainty, Move, Outcome, Program, ScriptRepair, TableRepair, ValueRepair, repair_table,
    },
    scan::Session,
};
use eframe::egui::{self, Button, Color32, Context, RichText, ScrollArea, Ui};
use std::{
    collections::BTreeSet,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

type Answer = Result<TableRepair, String>;

struct CancellableProgram<'a>(&'a Session, &'a AtomicBool);

impl Program for CancellableProgram<'_> {
    fn bitness(&self) -> anyhow::Result<u32> {
        Program::bitness(self.0)
    }
    fn modules(&self) -> anyhow::Result<Vec<(String, u64, u64)>> {
        Program::modules(self.0)
    }
    fn read(&self, address: u64, len: usize) -> anyhow::Result<Vec<u8>> {
        Program::read(self.0, address, len)
    }
    fn data(&self) -> anyhow::Result<Vec<(Range<u64>, bool)>> {
        Program::data(self.0)
    }
    fn mapped_code(&self, module: Range<u64>) -> anyhow::Result<Vec<Range<u64>>> {
        Program::mapped_code(self.0, module)
    }
    fn check_progress(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.1.load(Ordering::Relaxed), "Repair search cancelled");
        Ok(())
    }
}

pub(super) enum Dialog {
    /// A script was not enabled because the game has other code there.
    Refused(Refused),
    Searching(mpsc::Receiver<Answer>, Arc<AtomicBool>),
    Found {
        repair: TableRepair,
        /// Entries to change.
        chosen: BTreeSet<usize>,
    },
    Failed(String),
}

enum Click {
    Close,
    Search,
    Enable,
    Apply,
}

fn outcome(result: Outcome) -> (Color32, &'static str) {
    match result {
        Outcome::Fits => (MUTED, tr("Already right for this version")),
        Outcome::Repaired => (ACCENT, tr("Found")),
        Outcome::Likely => (
            AMBER,
            tr("Probably found: several places have the same code"),
        ),
        Outcome::Missing => (AMBER, tr("Not found")),
        Outcome::Changed => (AMBER, tr("Found, but the game’s code has changed there")),
        Outcome::Unknown => (
            MUTED,
            tr("Cannot be checked: the original code is not known"),
        ),
    }
}

fn value_outcome(result: Outcome) -> (Color32, &'static str) {
    match result {
        Outcome::Fits => (MUTED, tr("Leads to a value")),
        Outcome::Repaired => (ACCENT, tr("Found")),
        Outcome::Likely | Outcome::Changed => {
            (AMBER, tr("Probably found: compare the value with the game"))
        }
        Outcome::Missing => (AMBER, tr("Not found: load a saved game and search again")),
        Outcome::Unknown => (
            MUTED,
            tr("Cannot be checked: there is no pointer to follow"),
        ),
    }
}

/// The name of an entry, with a box to choose it when it can be changed.
fn title(
    ui: &mut Ui,
    entry: usize,
    name: &str,
    usable: bool,
    (color, text): (Color32, &str),
    chosen: &mut BTreeSet<usize>,
) {
    ui.horizontal_wrapped(|ui| {
        if usable {
            let mut on = chosen.contains(&entry);
            if ui.checkbox(&mut on, name).changed() {
                if on {
                    chosen.insert(entry);
                } else {
                    chosen.remove(&entry);
                }
            }
        } else {
            ui.label(name);
        }
        ui.colored_label(color, text);
    });
}

fn move_label(ui: &mut Ui, step: &Move) {
    let mut line = format!("{} → {}", step.from, step.to);
    if step.certainty == Certainty::Guess && step.matches > 1 {
        let count = step.matches;
        line.push_str(&localized_format!(
            "  (nearest of {count})",
            "  (il più vicino di {count})"
        ));
    }
    ui.label(RichText::new(line).monospace().small());
}

fn script_row(ui: &mut Ui, script: &ScriptRepair, chosen: &mut BTreeSet<usize>) {
    let usable = script.script.is_some();
    let result = outcome(script.outcome);
    title(
        ui,
        script.entry,
        &script.description,
        usable,
        result,
        chosen,
    );
    ui.indent(script.entry, |ui| {
        for step in &script.moves {
            move_label(ui, step);
        }
        for place in &script.missing {
            let line = localized_format!("{place}: no clue", "{place}: nessun indizio");
            ui.colored_label(MUTED, RichText::new(line).monospace().small());
        }
    });
}

fn value_row(ui: &mut Ui, value: &ValueRepair, chosen: &mut BTreeSet<usize>) {
    let usable = value.address.is_some();
    let result = value_outcome(value.outcome);
    title(ui, value.entry, &value.description, usable, result, chosen);
    ui.indent(value.entry, |ui| {
        if let Some(step) = &value.step {
            move_label(ui, step);
        }
        if let Some(now) = &value.value {
            ui.label(localized_format!(
                "Value now: {now}",
                "Valore attuale: {now}"
            ));
        }
    });
}

impl Editor {
    /// Look for the code of every script in the connected game.
    pub(super) fn search_repairs(&mut self, ctx: &Context, session: Arc<Session>) {
        if let Some(Dialog::Searching(_, cancel)) = &self.repair {
            cancel.store(true, Ordering::Relaxed);
        }
        let table: Table = self.table.clone();
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let wake = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("table-repair".into())
            .spawn(move || {
                let program = CancellableProgram(&session, &worker_cancel);
                let answer = repair_table(&program, &table).map_err(|e| i18n::engine(&e));
                let _ = tx.send(answer);
                wake.request_repaint();
            });
        self.repair = Some(match spawned {
            Ok(_) => Dialog::Searching(rx, cancel),
            Err(e) => Dialog::Failed(e.to_string()),
        });
    }

    pub(super) fn rekey_repair(&mut self, old_keys: &[usize]) {
        if let Some(Dialog::Refused(refused)) = &mut self.repair
            && let Some(at) = old_keys.iter().position(|&k| k == refused.root)
            && let Some(entry) = self.table.entries.get(at)
        {
            refused.root = entry.key();
        }
    }

    pub(super) fn draw_repair(&mut self, ctx: &Context) {
        if let Some(refused) = self.scripts.take_refused()
            && self.repair.is_none()
        {
            self.repair = Some(Dialog::Refused(refused));
        }
        let Some(mut dialog) = self.repair.take() else {
            return;
        };
        if let Dialog::Searching(rx, _) = &dialog {
            match rx.try_recv() {
                Ok(Ok(repair)) => {
                    let scripts = repair.scripts.iter().map(|s| (s.entry, s.outcome));
                    let values = repair.values.iter().map(|v| (v.entry, v.outcome));
                    let sure = scripts
                        .chain(values)
                        .filter(|(_, outcome)| *outcome == Outcome::Repaired);
                    dialog = Dialog::Found {
                        chosen: sure.map(|(entry, _)| entry).collect(),
                        repair,
                    };
                }
                Ok(Err(e)) => dialog = Dialog::Failed(e),
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(50));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    dialog = Dialog::Failed(tr("The search stopped unexpectedly").into());
                }
            }
        }
        let busy = self.scripts.engaged();
        let mut click = None;
        let modal = egui::Modal::new("table-repair".into()).show(ctx, |ui| {
            ui.set_max_width(620.);
            match &mut dialog {
                Dialog::Refused(refused) => draw_refused(ui, refused, &mut click),
                Dialog::Searching(_, _) => {
                    ui.heading(tr("Repair the table for this version"));
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(tr("Looking for the original code in the game…"));
                    });
                    if ui.button(tr("Cancel")).clicked() {
                        click = Some(Click::Close);
                    }
                }
                Dialog::Found { repair, chosen } => {
                    draw_found(ui, repair, chosen, busy, &mut click);
                }
                Dialog::Failed(reason) => {
                    ui.heading(tr("Repair the table for this version"));
                    ui.colored_label(Color32::LIGHT_RED, reason.as_str());
                    if ui.button(tr("Close")).clicked() {
                        click = Some(Click::Close);
                    }
                }
            }
        });
        if modal.should_close() {
            click = click.or(Some(Click::Close));
        }
        match (click, dialog) {
            (None, dialog) => self.repair = Some(dialog),
            (Some(Click::Search), dialog) => {
                if let Dialog::Searching(_, cancel) = &dialog {
                    cancel.store(true, Ordering::Relaxed);
                }
                match self.scripts.session() {
                    Some(session) => self.search_repairs(ctx, session),
                    None => drop(dialog),
                }
            }
            (Some(Click::Enable), Dialog::Refused(refused)) => {
                self.scripts.accept_version(refused.script);
                let root = refused.root;
                if let Some(i) = self.table.entries.iter().position(|e| e.key() == root) {
                    let _ = self.scripts.toggle(ctx, &self.table, i);
                }
            }
            (Some(Click::Apply), Dialog::Found { repair, chosen }) => {
                self.apply_repairs(&repair, &chosen);
            }
            (Some(_), Dialog::Searching(_, cancel)) => {
                cancel.store(true, Ordering::Relaxed);
            }
            (Some(_), _) => {}
        }
    }

    fn apply_repairs(&mut self, repair: &TableRepair, chosen: &BTreeSet<usize>) {
        let mut before = Vec::new();
        for &entry in chosen {
            match repair.apply_entry(&mut self.table, entry) {
                Ok(Some(old)) => {
                    self.scripts.clear_error(old.key());
                    before.push((entry, old));
                }
                Ok(None) => {}
                Err(e) => {
                    self.repair = Some(Dialog::Failed(i18n::engine(&e)));
                    break;
                }
            }
        }
        if !before.is_empty() {
            self.organization.remember_values(before);
            self.support = None;
            self.scripts.remap(&self.table);
            self.watches.revalidate(&self.table);
        }
    }
}

fn draw_refused(ui: &mut Ui, refused: &Refused, click: &mut Option<Click>) {
    ui.heading(tr("Made for another version of the game?"));
    let name = &refused.description;
    ui.label(localized_format!(
        "“{name}” was not activated, because the game has different code where the script would write. Activating it could crash the game.",
        "“{name}” non è stato attivato, perché il gioco ha un codice diverso nel punto in cui lo script scriverebbe. Attivarlo potrebbe far chiudere il gioco."
    ));
    ScrollArea::vertical().max_height(260.).show(ui, |ui| {
        for place in &refused.mismatches {
            ui.separator();
            ui.label(RichText::new(&place.address).monospace().strong());
            egui::Grid::new(&place.address).show(ui, |ui| {
                ui.colored_label(MUTED, tr("Script expects"));
                ui.label(RichText::new(&place.expected).monospace());
                ui.end_row();
                ui.colored_label(MUTED, tr("Game has"));
                let found = if place.found.is_empty() {
                    tr("Unavailable")
                } else {
                    &place.found
                };
                ui.label(RichText::new(found).monospace());
                ui.end_row();
            });
        }
    });
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        if primary(ui, tr("Look for the new addresses")).clicked() {
            *click = Some(Click::Search);
        }
        if ui.button(tr("Activate anyway")).clicked() {
            *click = Some(Click::Enable);
        }
        if ui.button(tr("Cancel")).clicked() {
            *click = Some(Click::Close);
        }
    });
}

fn draw_found(
    ui: &mut Ui,
    repair: &TableRepair,
    chosen: &mut BTreeSet<usize>,
    busy: bool,
    click: &mut Option<Click>,
) {
    ui.heading(tr("Repair the table for this version"));
    if repair.scripts.is_empty() && repair.values.is_empty() {
        ui.label(tr(
            "Nothing here uses a fixed address in this game, so there is nothing to repair.",
        ));
    } else {
        ui.label(tr(
            "Choose what to update. Your file does not change until you save a copy.",
        ));
        ScrollArea::vertical().max_height(380.).show(ui, |ui| {
            for script in &repair.scripts {
                ui.separator();
                script_row(ui, script, chosen);
            }
            for value in &repair.values {
                ui.separator();
                value_row(ui, value, chosen);
            }
        });
    }
    if busy {
        ui.colored_label(AMBER, tr("Deactivate the active scripts first."));
    }
    ui.separator();
    ui.horizontal(|ui| {
        let n = chosen.len();
        if repair.scripts.iter().any(|s| s.script.is_some())
            || repair.values.iter().any(|v| v.address.is_some())
        {
            let text = localized_format!("Update selected ({n})", "Aggiorna selezionati ({n})");
            if ui.add_enabled(n > 0 && !busy, Button::new(text)).clicked() {
                *click = Some(Click::Apply);
            }
        }
        if ui.button(tr("Close")).clicked() {
            *click = Some(Click::Close);
        }
    });
}
