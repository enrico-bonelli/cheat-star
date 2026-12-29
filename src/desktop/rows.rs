//! Turning several rows on or off at once. Scripts run one at a time, values
//! are frozen or released immediately.
use super::*;
use std::collections::VecDeque;

/// Scripts still to be switched, by entry key.
pub(super) struct Batch {
    queue: VecDeque<usize>,
    on: bool,
    current: Option<usize>,
    failed: Vec<String>,
}

/// Rows that wait for permission to write.
pub(super) struct Request {
    pub keys: Vec<usize>,
    pub scripts: bool,
}

impl Editor {
    pub(super) fn position(&self, key: usize) -> Option<usize> {
        self.table.entries.iter().position(|e| e.key() == key)
    }

    /// Scripts and values among these entries. Other rows cannot be on.
    pub(super) fn switchable(&self, keys: &[usize]) -> (Vec<usize>, Vec<usize>) {
        let mut scripts = Vec::new();
        let mut values = Vec::new();
        for &key in keys {
            let Some(index) = self.position(key) else {
                continue;
            };
            if scripts::is_toggleable(&self.table, index) {
                scripts.push(key);
            } else if self.table.watch(index).is_ok() {
                values.push(key);
            }
        }
        (scripts, values)
    }

    pub(super) fn is_on(&self, key: usize) -> bool {
        self.scripts.is_active(key) || self.watches.is_frozen(key)
    }

    pub(super) fn switching(&self) -> bool {
        self.batch.is_some()
    }

    pub(super) fn selected_keys(&self) -> Vec<usize> {
        self.selected_indices()
            .into_iter()
            .map(|i| self.table.entries[i].key())
            .collect()
    }

    /// Turn rows on or off, or ask for the missing permission first.
    pub(super) fn switch_rows(&mut self, keys: Vec<usize>, on: bool) {
        if self.batch.is_some() {
            return;
        }
        let (mut scripts, values) = self.switchable(&keys);
        scripts.retain(|&key| self.scripts.is_active(key) != on);
        let writable = self.watches.writable();
        let allowed = writable && (scripts.is_empty() || self.scripts.allow_scripts());
        if on && !allowed && !(scripts.is_empty() && values.is_empty()) {
            self.request_rows = Some(Request {
                scripts: !scripts.is_empty(),
                keys,
            });
            return;
        }
        if on {
            if let Err(error) = self.freeze_keys(&values) {
                self.notice = Some(error);
            }
        } else {
            for key in values {
                self.watches.unfreeze(key);
            }
            // Undo in reverse: later scripts can depend on earlier ones.
            scripts.sort_by_key(|&key| std::cmp::Reverse(self.scripts.activated_at(key)));
        }
        if !scripts.is_empty() {
            self.batch = Some(Batch {
                queue: scripts.into(),
                on,
                current: None,
                failed: Vec::new(),
            });
        }
    }

    /// Start the next script of a batch. Call on every frame.
    pub(super) fn advance_batch(&mut self, ctx: &Context) {
        let Some(mut batch) = self.batch.take() else {
            return;
        };
        let waiting = self.scripts.busy()
            || self.scripts.modal_open()
            || self.scripts.has_refused()
            || self.repair.is_some();
        if waiting {
            self.batch = Some(batch);
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        }
        if let Some(key) = batch.current.take()
            && self.scripts.is_active(key) != batch.on
        {
            self.batch_failure(&mut batch, key);
        }
        // Without permission nothing else can run, for example after a detach.
        while self.scripts.can_execute()
            && let Some(key) = batch.queue.pop_front()
        {
            // A parent may already have switched its children.
            let Some(index) = self.position(key) else {
                continue;
            };
            if self.scripts.is_active(key) == batch.on {
                continue;
            }
            if self.scripts.toggle(ctx, &self.table, index).is_ok() {
                batch.current = Some(key);
                self.batch = Some(batch);
                ctx.request_repaint();
                return;
            }
            self.batch_failure(&mut batch, key);
        }
        let count = batch.failed.len();
        if count > 0 {
            let names = batch.failed.join(", ");
            self.notice = Some(if batch.on {
                localized_format!(
                    "Not activated ({count}): {names}",
                    "Non attivate ({count}): {names}"
                )
            } else {
                localized_format!(
                    "Still active ({count}): {names}",
                    "Ancora attive ({count}): {names}"
                )
            });
        }
    }

    fn batch_failure(&self, batch: &mut Batch, key: usize) {
        if let Some(index) = self.position(key) {
            let name = &self.table.entries[index].description.value;
            batch.failed.push(name.chars().take(60).collect());
        }
    }

    /// Rows get new keys when a saved copy replaces the open table.
    pub(super) fn rekey_batch(&mut self, old_keys: &[usize]) {
        if let Some(batch) = &mut self.batch {
            let entries = &self.table.entries;
            let new = |key: &usize| {
                let at = old_keys.iter().position(|old| old == key)?;
                entries.get(at).map(cheat_star::Entry::key)
            };
            batch.queue = batch.queue.iter().filter_map(new).collect();
            batch.current = batch.current.as_ref().and_then(new);
        }
    }

    /// Move through the rows and switch them from the keyboard.
    pub(super) fn row_keys(&mut self, ctx: &Context, rows: &[usize]) {
        const PAGE: usize = 10;
        let Some(index) = self.selected else { return };
        let Ok(at) = rows.binary_search(&index) else {
            return;
        };
        let last = rows.len() - 1;
        let mut target = None;
        let mut extend = false;
        let mut fold = None;
        let mut switch = false;
        ctx.input_mut(|input| {
            for (key, to) in [
                (Key::ArrowUp, at.saturating_sub(1)),
                (Key::ArrowDown, (at + 1).min(last)),
                (Key::PageUp, at.saturating_sub(PAGE)),
                (Key::PageDown, (at + PAGE).min(last)),
                (Key::Home, 0),
                (Key::End, last),
            ] {
                // Shift first: a pattern without it also accepts the key with it.
                if input.consume_key(Modifiers::SHIFT, key) {
                    (target, extend) = (Some(to), true);
                } else if !input.modifiers.alt && input.consume_key(Modifiers::NONE, key) {
                    target = Some(to);
                }
            }
            for (key, closed) in [(Key::ArrowLeft, true), (Key::ArrowRight, false)] {
                if input.consume_key(Modifiers::NONE, key) {
                    fold = Some(closed);
                }
            }
            switch = input.consume_key(Modifiers::NONE, Key::Space);
        });
        if let Some(closed) = fold {
            let entry = &self.table.entries[index];
            let is_group = entry.end > index + 1 && !entry.options().always_hide_children;
            if is_group && self.query.is_empty() && self.collapsed[index] != closed {
                self.collapsed[index] = closed;
            } else if closed && let Some(parent) = entry.parent {
                target = rows.binary_search(&parent).ok();
            }
        }
        if let Some(to) = target {
            let modifiers = if extend {
                Modifiers::SHIFT
            } else {
                Modifiers::NONE
            };
            self.organization
                .click(&mut self.selected, rows[to], rows, modifiers, false);
            self.show_lua = false;
            self.scroll_to_selected = true;
        }
        if switch {
            let on = !self.is_on(self.table.entries[index].key());
            self.switch_rows(self.selected_keys(), on);
        }
    }

    /// Context menu for several rows.
    pub(super) fn several_menu(&mut self, ui: &mut Ui) {
        let keys = self.selected_keys();
        let (scripts, values) = self.switchable(&keys);
        let count = scripts.len() + values.len();
        let ready = !self.switching() && !self.scripts.busy() && !self.scripts.modal_open();
        for (title, on) in [
            (
                localized_format!("Activate {count} entries", "Attiva {count} voci"),
                true,
            ),
            (
                localized_format!("Deactivate {count} entries", "Disattiva {count} voci"),
                false,
            ),
        ] {
            let mut all = scripts.iter().chain(&values);
            let useful = all.any(|&key| self.is_on(key) != on);
            if ui
                .add_enabled(ready && useful, Button::new(title))
                .clicked()
            {
                self.switch_rows(keys.clone(), on);
                ui.close();
            }
        }
        if !values.is_empty() && self.watches.connected() {
            let n = values.len();
            if ui
                .button(localized_format!(
                    "Change {n} values…",
                    "Modifica {n} valori…"
                ))
                .clicked()
            {
                if self.watches.writable() {
                    self.open_batch_edit(values);
                } else {
                    self.request_batch_edit = Some(values);
                }
                ui.close();
            }
        }
        ui.separator();
        self.organization
            .actions(ui, &self.table, self.selected, false);
    }

    /// Commands for several rows, under the list so that rows stay in place.
    pub(super) fn selection_bar(&mut self, ui: &mut Ui) {
        let keys = self.selected_keys();
        let count = keys.len();
        let (scripts, values) = self.switchable(&keys);
        let any = |on: bool| {
            let mut all = scripts.iter().chain(&values);
            all.any(|&key| self.is_on(key) == on)
        };
        let (can_start, can_stop) = (any(false), any(true));
        let ready = !self.switching() && !self.scripts.busy() && !self.scripts.modal_open();
        let mut switch = None;
        let mut command = None;
        ui.horizontal(|ui| {
            ui.strong(localized_format!("{count} selected", "{count} selezionate"));
            if ui
                .add_enabled(ready && can_start, Button::new(tr("Activate")))
                .on_hover_text(tr("Run the scripts and freeze the values · Space"))
                .clicked()
            {
                switch = Some(true);
            }
            if ui
                .add_enabled(ready && can_stop, Button::new(tr("Deactivate")))
                .on_hover_text(tr("Stop the scripts and release the values · Space"))
                .clicked()
            {
                switch = Some(false);
            }
            if !values.is_empty()
                && self.watches.connected()
                && ui.button(tr("Change values…")).clicked()
            {
                if self.watches.writable() {
                    self.open_batch_edit(values.clone());
                } else {
                    self.request_batch_edit = Some(values.clone());
                }
            }
            if ui.available_width() > 230. {
                if ui.button(tr("Group")).on_hover_text("Ctrl+G").clicked() {
                    command = Some(organize::Command::Arrange(cheat_star::Arrange::Group));
                }
                if ui.button(tr("Duplicate")).on_hover_text("Ctrl+D").clicked() {
                    command = Some(organize::Command::Duplicate);
                }
            }
            if ui.button(tr("Delete")).on_hover_text("Del").clicked() {
                command = Some(organize::Command::Delete);
            }
            if ui
                .button("×")
                .on_hover_text(tr("Keep only the last row selected"))
                .clicked()
            {
                self.organization.reset_selection();
            }
        });
        if let Some(on) = switch {
            self.switch_rows(keys, on);
        }
        if command.is_some() {
            self.organization.pending = command;
        }
    }
}

/// State of the box in front of a row.
pub(super) struct Check {
    pub on: bool,
    pub running: bool,
    pub failed: bool,
    pub ready: bool,
    pub color: Color32,
}

pub(super) const BOX: f32 = 15.;

pub(super) fn paint_box(painter: &egui::Painter, center: egui::Pos2, check: &Check, hot: bool) {
    let rect = egui::Rect::from_center_size(center, egui::Vec2::splat(BOX));
    let fill = if check.on { check.color } else { INK };
    let edge = if check.running {
        AMBER
    } else if check.on {
        check.color
    } else if check.failed {
        Color32::LIGHT_RED
    } else if hot {
        TEXT
    } else if check.ready {
        MUTED
    } else {
        MUTED.gamma_multiply(0.6)
    };
    painter.rect(rect, 3., fill, (1.3, edge), egui::StrokeKind::Inside);
    if check.running {
        for step in [-3.5, 0., 3.5] {
            painter.circle_filled(
                center + vec2(step, 0.),
                1.2,
                if check.on { INK } else { AMBER },
            );
        }
    } else if check.on {
        let tick = [(-3.5, 0.2), (-1.0, 2.8), (3.7, -2.8)];
        painter.add(egui::Shape::line(
            tick.into_iter().map(|(x, y)| center + vec2(x, y)).collect(),
            (1.9, INK),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::tests::{checkbox, click, click_primary, frame, label, shortcut};
    use cheat_star::scan::Launched;
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
        sync::Arc,
        time::Duration,
    };

    const NAME: &str = "desktop::rows::tests::rows_switch_together_and_failures_are_named";

    fn settle(ctx: &Context, app: &mut App) -> egui::FullOutput {
        for _ in 0..400 {
            frame(ctx, app, vec![]);
            let doc = app.doc.as_ref().unwrap();
            if !doc.switching() && !doc.scripts.busy() && app.after_write.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        frame(ctx, app, vec![])
    }

    fn on(app: &App) -> Vec<bool> {
        let doc = app.doc.as_ref().unwrap();
        let entries = doc.table.entries.iter();
        entries.map(|e| doc.is_on(e.key())).collect()
    }

    #[test]
    fn rows_switch_together_and_failures_are_named() {
        if std::env::var_os("CHEAT_STAR_ROWS_FIXTURE").is_some() {
            let values = [7i32, 0, 0, 0].map(std::sync::atomic::AtomicI32::new);
            println!("\nready {:x}", values.as_ptr() as usize);
            let _ = std::io::stdin().lock().lines().next();
            std::hint::black_box(&values);
            return;
        }
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", NAME, "--nocapture"])
            .env("CHEAT_STAR_ROWS_FIXTURE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut game = Launched::spawn(&mut cmd).unwrap();
        let mut lines = BufReader::new(game.child_mut().stdout.take().unwrap()).lines();
        let at = lines
            .by_ref()
            .map(Result::unwrap)
            .find_map(|s| u64::from_str_radix(s.strip_prefix("ready ")?, 16).ok())
            .unwrap();
        // Each script writes the next number of a counter, to show the order.
        let step = |slot: u64| {
            format!(
                "local n = readInteger(0x{:X}) + 1 writeInteger(0x{:X}, n) writeInteger(0x{:X}, n)",
                at + 4,
                at + 4,
                at + slot
            )
        };
        let script = |id: u32, name: &str, enable: &str, disable: &str| {
            format!(
                "<CheatEntry><ID>{id}</ID><Description>\"{name}\"</Description>\
                 <VariableType>Auto Assembler Script</VariableType><AssemblerScript>\
                 {{$lua}}\n[ENABLE]\n{enable}\n[DISABLE]\n{disable}\n</AssemblerScript></CheatEntry>"
            )
        };
        let table = format!(
            "<CheatTable><CheatEntries>{}{}{}<CheatEntry><ID>4</ID>\
             <Description>\"Gold\"</Description><VariableType>4 Bytes</VariableType>\
             <Address>{at:X}</Address></CheatEntry></CheatEntries></CheatTable>",
            script(1, "First", &step(8), &step(8)),
            script(2, "Broken", "error('no')", ""),
            script(3, "Last", &step(12), &step(12)),
        );

        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        app.scanner.hidden = true;
        app.doc = Some(Editor::new(Table::parse(table).unwrap(), None));
        app.scanner.session = Some(Arc::new(game.attach().unwrap()));
        frame(&ctx, &mut app, vec![]);
        let read = |app: &App| {
            let session = app.scanner.session.as_ref().unwrap();
            let bytes = session.read_bytes(at, 16).unwrap();
            let words = bytes.as_chunks::<4>().0;
            words
                .iter()
                .map(|w| i32::from_le_bytes(*w))
                .collect::<Vec<_>>()
        };

        // One question covers the missing permission for all rows.
        shortcut(&ctx, &mut app, Key::A, Modifiers::COMMAND);
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "4 selected").is_some());
        click(&ctx, &mut app, "Activate");
        frame(&ctx, &mut app, vec![]);
        assert_eq!(on(&app), [false; 4]);
        click(&ctx, &mut app, "Enable & activate");
        let out = settle(&ctx, &mut app);
        assert_eq!(on(&app), [true, false, true, true]);
        assert_eq!(app.error.as_deref(), Some("Not activated (1): Broken"));
        assert_eq!(read(&app), [7, 2, 1, 2], "top to bottom");
        assert!(checkbox(&out, "Gold", true).is_some());
        assert!(checkbox(&out, "Broken", false).is_some());
        assert_eq!(app.doc.as_ref().unwrap().selected_indices().len(), 4);

        // A box inside the selection stands for all rows. Newest first.
        click_primary(&ctx, &mut app, checkbox(&out, "Gold", true).unwrap());
        settle(&ctx, &mut app);
        assert_eq!(on(&app), [false; 4]);
        assert_eq!(read(&app), [7, 4, 4, 3], "bottom to top");

        // Keyboard: one row, then a range.
        shortcut(&ctx, &mut app, Key::Home, Modifiers::NONE);
        shortcut(&ctx, &mut app, Key::Space, Modifiers::NONE);
        settle(&ctx, &mut app);
        assert_eq!(on(&app), [true, false, false, false]);
        shortcut(&ctx, &mut app, Key::End, Modifiers::NONE);
        shortcut(&ctx, &mut app, Key::ArrowUp, Modifiers::SHIFT);
        assert_eq!(app.doc.as_ref().unwrap().selected_indices(), [2, 3]);
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(2));
        shortcut(&ctx, &mut app, Key::Space, Modifiers::NONE);
        settle(&ctx, &mut app);
        assert_eq!(on(&app), [true, false, true, true]);

        // Active scripts are never deleted. Released ones are, as one edit.
        click(&ctx, &mut app, "Delete");
        frame(&ctx, &mut app, vec![]);
        assert_eq!(app.doc.as_ref().unwrap().table.entries.len(), 4);
        click(&ctx, &mut app, "Deactivate");
        settle(&ctx, &mut app);
        assert_eq!(on(&app), [true, false, false, false]);
        shortcut(&ctx, &mut app, Key::Delete, Modifiers::NONE);
        frame(&ctx, &mut app, vec![]);
        assert_eq!(app.doc.as_ref().unwrap().table.entries.len(), 2);
        shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
        frame(&ctx, &mut app, vec![]);
        assert_eq!(app.doc.as_ref().unwrap().table.entries.len(), 4);
    }

    #[test]
    fn arrows_fold_groups_and_leave_typing_alone() {
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        app.example();
        app.scanner.hidden = true;
        frame(&ctx, &mut app, vec![]);
        let group = {
            let doc = app.doc.as_mut().unwrap();
            let mut entries = doc.table.entries.iter().enumerate();
            let at = entries.position(|(i, e)| e.end > i + 1 && e.parent.is_none());
            doc.selected = at;
            at.unwrap()
        };
        let folded = |app: &App| app.doc.as_ref().unwrap().collapsed[group];
        shortcut(&ctx, &mut app, Key::ArrowRight, Modifiers::NONE);
        assert!(!folded(&app));
        shortcut(&ctx, &mut app, Key::ArrowDown, Modifiers::NONE);
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(group + 1));
        // From a child, first back to its group.
        shortcut(&ctx, &mut app, Key::ArrowLeft, Modifiers::NONE);
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(group));
        assert!(!folded(&app));
        shortcut(&ctx, &mut app, Key::ArrowLeft, Modifiers::NONE);
        assert!(folded(&app));
        shortcut(&ctx, &mut app, Key::F, Modifiers::COMMAND);
        shortcut(&ctx, &mut app, Key::ArrowDown, Modifiers::NONE);
        assert_eq!(app.doc.as_ref().unwrap().selected, Some(group));
    }
}
