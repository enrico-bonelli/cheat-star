//! Keep execution out of the editor. Only an explicit inspection compiles Lua.
use crate::{Editor, MUTED, i18n::tr};
use cheat_star::lua::Capability;
use eframe::egui::Ui;

impl Editor {
    pub(super) fn inspect_support(&mut self, ui: &mut Ui, index: usize) {
        let e = &self.table.entries[index];
        if e.script.is_none() && e.kind != "Group" {
            return;
        }
        let key = e.key();
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(MUTED, tr("Preview only"));
            if ui.button(tr("Check entry")).clicked() {
                self.support = Some((key, self.table.capability(index)));
            }
        });
        let Some((_, status)) = self.support.as_ref().filter(|(k, _)| *k == key) else {
            return;
        };
        let message = match status {
            Capability::Group {
                requires_children: true,
            } => tr("Group · allow each child explicitly in the CLI.").to_owned(),
            Capability::Group { .. } => {
                tr("Group · folding does not activate children.").to_owned()
            }
            Capability::Offline => {
                tr("Compiled · offline CLI only. Execution untested.").to_owned()
            }
            Capability::LocalCandidate { line } => localized_format!(
                "Line {line} · check local data with --check-mixed --local-data",
                "Riga {line} · verifica i dati locali con --check-mixed --local-data"
            ),
            Capability::Image { operation, line } => {
                let at = line
                    .map(|n| localized_format!("line {n} · ", "riga {n} · "))
                    .unwrap_or_default();
                localized_format!(
                    "{at}{operation} · requires an image. Execution untested.",
                    "{at}{operation} · richiede un’immagine. Esecuzione non provata."
                )
            }
            Capability::Watch { .. } => tr("Read only").to_owned(),
            Capability::Blocked { reason } => {
                localized_format!("Blocked · {reason}", "Bloccata · {reason}")
            }
        };
        ui.label(message);
    }
}
