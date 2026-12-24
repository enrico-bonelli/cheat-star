//! Keep execution out of the editor. Only an explicit inspection compiles Lua.
use crate::desktop::{Editor, MUTED, i18n::tr};
use cheat_star::lua::Capability;
use eframe::egui::Ui;

pub(super) struct Inspection {
    key: usize,
    status: Capability,
    calls: anyhow::Result<Option<cheat_star::lua::LocalApiReport>>,
}

impl Editor {
    pub(super) fn inspect_support(&mut self, ui: &mut Ui, index: usize) {
        let e = &self.table.entries[index];
        if e.script.is_none() && e.kind != "Group" {
            match self.table.watch(index) {
                Ok(_) if self.watches.value(index).is_some() => ui.weak(localized_format!(
                    "Current reading · read only",
                    "Lettura corrente · sola lettura"
                )),
                Ok(_) if self.watches.contains(index) => ui.weak(localized_format!(
                    "Waiting for a valid reading",
                    "In attesa di una lettura valida"
                )),
                Ok(plan) => {
                    let name = plan.symbol().or_else(|| plan.module()).unwrap_or_default();
                    ui.weak(
                        localized_format!(
                            "Monitoring requires a session · {name}",
                            "Monitoraggio disponibile in sessione · {name}"
                        )
                        .trim_end_matches(" · "),
                    )
                }
                Err(error) => ui.weak(crate::desktop::i18n::engine(&error)),
            };
            return;
        }
        let key = e.key();
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(MUTED, tr("Preview only"));
            if ui.button(tr("Check entry")).clicked() {
                self.support = Some(Inspection {
                    key,
                    status: self.table.capability(index),
                    calls: self.table.entry_calls(index),
                });
            }
        });
        let Some(Inspection { status, calls, .. }) = self.support.as_ref().filter(|x| x.key == key)
        else {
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
                let reason = crate::desktop::i18n::diagnostic(reason);
                localized_format!("Blocked · {reason}", "Bloccata · {reason}")
            }
        };
        ui.label(message);
        match calls {
            Ok(Some(report)) => {
                let (read, write, unknown) = (
                    report.image_calls,
                    report.simulation_calls,
                    report.unresolved_calls,
                );
                ui.weak(localized_format!(
                    "Direct calls · image {read} · simulated writes {write} · unresolved {unknown}",
                    "Chiamate dirette · immagine {read} · scritture simulate {write} · irrisolte {unknown}"
                ));
                for group in report
                    .globals
                    .iter()
                    .filter(|g| g.availability == cheat_star::lua::Availability::Unresolved)
                    .take(4)
                {
                    if let Some(site) = group.examples.first() {
                        let (name, line) = (&group.name, site.line);
                        ui.label(localized_format!(
                            "{name} · line {line}",
                            "{name} · riga {line}"
                        ));
                    }
                }
            }
            Ok(None) => {}
            Err(error) => {
                ui.label(crate::desktop::i18n::engine(error));
            }
        }
    }
}
