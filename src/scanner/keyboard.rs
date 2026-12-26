use super::*;
use egui::{Context, Key, Modifiers};

impl Scanner {
    pub(crate) fn shortcuts(&mut self, ctx: &Context) {
        let pressed = |mods, key| ctx.input_mut(|input| input.consume_key(mods, key));
        if let Some(job) = &self.job {
            if pressed(Modifiers::NONE, Key::Escape) {
                job.progress.cancel();
            }
            return;
        }
        if self.switching.is_some() {
            if pressed(Modifiers::NONE, Key::Escape) {
                self.attaching.invalidate();
                self.switching = None;
            }
            return;
        }
        if pressed(Modifiers::COMMAND, Key::R) {
            self.range = Some(Default::default());
        } else if pressed(Modifiers::COMMAND, Key::K) {
            self.hidden = false;
            self.focus_process = true;
        } else if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::D) {
            self.requested = Some(None);
        } else if !self.hidden && !self.picker_open {
            let first = pressed(Modifiers::NONE, Key::F5);
            if first || pressed(Modifiers::NONE, Key::F6) {
                if let Err(e) = self.start(first) {
                    self.error = Some(crate::desktop::i18n::engine(&e));
                }
            } else if pressed(Modifiers::COMMAND, Key::Enter)
                && let Some(set) = &self.results
            {
                let snapshot = &set.snapshot;
                if self.selection.rows.is_empty() && snapshot.count() == 1 {
                    if let Some(record) = snapshot.record(0, String::new()) {
                        self.transfer = Some(Transfer::Single(0, record));
                    }
                } else if !self.selection.rows.is_empty() {
                    let records = self
                        .selection
                        .rows
                        .iter()
                        .filter_map(|&i| snapshot.record(i, String::new()))
                        .collect();
                    self.transfer = Some(Transfer::Batch(records));
                } else {
                    self.error = Some(tr("Select results or narrow the scan to one match.").into());
                }
            }
        }
    }
}
