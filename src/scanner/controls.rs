use super::*;
impl Scanner {
    fn snapshot_limit(&mut self, ui: &mut Ui) {
        if self.unknown
            && self.estimate.is_none()
            && let Some(game) = &self.selected
            && let Some(result) = self.estimating.poll(ui.ctx(), || {
                let game = game.clone();
                move || game.coverage_mib()
            })
        {
            self.estimate = Some(result);
        }
        ui.label(tr("Limit"));
        ui.add(
            egui::DragValue::new(self.limit_mib.get_or_insert(512))
                .range(1..=4096)
                .suffix(" MiB")
                .speed(32.),
        )
        .on_hover_text(tr(
            "MiB of address space per snapshot. Undo and the current search may coexist.",
        ));
        if !self.unknown {
            ui.small(tr("of matching pages"));
        } else if let Some(Err(error)) = &self.estimate {
            ui.colored_label(Color32::LIGHT_RED, crate::desktop::i18n::engine(error));
        } else if let Some(Ok(size)) = self.estimate {
            if size > self.limit_mib.unwrap_or(512) as u64 {
                ui.colored_label(
                    Color32::LIGHT_RED,
                    localized_format!(
                        "{size} MiB mapped. Uncommitted private anonymous pages will be skipped.",
                        "{size} MiB mappati. Le pagine anonime private mai allocate saranno escluse."
                    ),
                );
                if size > 4096 {
                    return;
                }
                let suggested = size.next_multiple_of(256) as usize;
                if ui
                    .button(localized_format!(
                        "Use {suggested} MiB",
                        "Usa {suggested} MiB"
                    ))
                    .on_hover_text(localized_format!(
                        "{size} MiB mapped at selection",
                        "{size} MiB mappati alla selezione"
                    ))
                    .clicked()
                {
                    self.limit_mib = Some(suggested);
                    self.error = None;
                }
            } else {
                ui.small(localized_format!(
                    "~{size} MiB mapped",
                    "~{size} MiB mappati"
                ));
            }
        }
    }

    pub fn focus_value(&mut self) {
        if self.job.is_none() {
            self.hidden = false;
            self.unknown = false;
            if self.mode != Mode::Between {
                self.mode = Mode::Exact;
            }
            self.focus_value = true;
        }
    }

    pub(super) fn can_refine(&self) -> bool {
        !self.unknown
            && self.results.as_ref().is_some_and(|s| {
                s.snapshot.count() > 0
                    && s.snapshot.kind() == self.kind
                    && s.snapshot.unaligned() == (self.unaligned && self.can_unalign())
            })
    }

    pub(super) fn controls(&mut self, ui: &mut Ui) {
        if let Some(job) = &self.job {
            ui.label(job.terms.label());
            ui.horizontal(|ui| {
                ui.add(
                    egui::ProgressBar::new(job.progress.fraction())
                        .show_percentage()
                        .desired_width(ui.available_width() - 88.),
                );
                if ui.button(tr("Cancel")).clicked() {
                    job.progress.cancel();
                }
            });
            return;
        }
        if !self.can_refine() && self.mode != Mode::Between {
            self.mode = Mode::Exact;
        }
        let previous = self.kind;
        ui.horizontal(|ui| {
            let width = ui.available_width() - 108.;
            crate::desktop::kind_picker(ui, "type", &mut self.kind, width);
            if previous != self.kind {
                self.unknown = false;
                if !self.can_unalign() {
                    self.unaligned = false;
                }
                self.estimating.invalidate();
                self.estimate = None;
                self.mode = Mode::Exact;
                self.error = None;
            }
            ui.add_enabled_ui(!self.unknown, |ui| {
                egui::ComboBox::from_id_salt("filter")
                    .width(99.)
                    .selected_text(self.mode.title())
                    .show_ui(ui, |ui| {
                        for mode in [
                            Mode::Exact,
                            Mode::Between,
                            Mode::Changed,
                            Mode::Unchanged,
                            Mode::Increased,
                            Mode::Decreased,
                        ] {
                            if (!self.can_refine() && !matches!(mode, Mode::Exact | Mode::Between))
                                || self.kind.text()
                                    && matches!(
                                        mode,
                                        Mode::Between | Mode::Increased | Mode::Decreased
                                    )
                            {
                                continue;
                            }
                            ui.selectable_value(&mut self.mode, mode, mode.title());
                        }
                    })
                    .response
                    .on_hover_text(tr(
                        "Choose Exact or Between for a first scan, or narrow existing matches",
                    ));
            });
        });
        let focus = std::mem::take(&mut self.focus_value);
        let compare = !matches!(self.mode, Mode::Exact | Mode::Between);
        let submit = if compare || self.unknown {
            let hint = if self.unknown {
                tr("Capture a baseline, then change the value in game.")
            } else {
                tr("Compare with the last scan. No value needed.")
            };
            ui.add(egui::Label::new(RichText::new(hint).small().color(MUTED)).truncate())
                .on_hover_text(hint);
            false
        } else if self.mode == Mode::Between {
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 42.) * 0.5;
                let lo = ui.add(
                    TextEdit::singleline(&mut self.value)
                        .hint_text(tr("Minimum"))
                        .desired_width(width),
                );
                if focus {
                    crate::desktop::focus_text(&lo, &self.value);
                }
                ui.label(tr("to"));
                let hi = ui.add(
                    TextEdit::singleline(&mut self.high)
                        .hint_text(tr("Maximum"))
                        .desired_width(width),
                );
                (lo.lost_focus() || hi.lost_focus())
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
            })
            .inner
        } else {
            let input = ui
                .add(
                    TextEdit::singleline(&mut self.value)
                        .id(ui.make_persistent_id("scan-value"))
                        .hint_text(match self.kind.fixed_decimals() {
                            Some(3) => tr("Exact value · e.g. 1.125"),
                            Some(_) => tr("Exact value · e.g. 1.00025"),
                            None if self.kind.text() => tr("Search text"),
                            None => tr("Exact value"),
                        })
                        .desired_width(f32::INFINITY),
                )
                .on_hover_text(tr("Focus value · Ctrl+L"));
            if focus {
                crate::desktop::focus_text(&input, &self.value);
            }
            input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
        };
        ui.horizontal_wrapped(|ui| {
            if !self.kind.text() {
                if ui
                    .checkbox(&mut self.unknown, tr("Unknown initial value"))
                    .changed()
                {
                    self.estimating.invalidate();
                    self.estimate = None;
                    self.error = None;
                    self.mode = Mode::Exact;
                }
                if self.can_unalign()
                    && ui
                        .checkbox(&mut self.unaligned, tr("Unaligned"))
                        .on_hover_text(tr(
                            "Check every byte. This may find more results and take longer.",
                        ))
                        .changed()
                {
                    if !self.can_refine() && self.mode != Mode::Between {
                        self.mode = Mode::Exact;
                    }
                    self.error = None;
                }
                if matches!(self.kind, Kind::F32 | Kind::F64)
                    && self.mode == Mode::Exact
                    && !self.unknown
                {
                    let mut rounded = !self.exact_float;
                    if ui
                        .checkbox(&mut rounded, tr("Rounded"))
                        .on_hover_text(tr(
                            "Match values that round to the typed decimal precision (Cheat Engine default)",
                        ))
                        .changed()
                    {
                        self.exact_float = !rounded;
                        self.error = None;
                    }
                }
            } else {
                ui.small(tr("Case sensitive"));
            }
        });
        let can_refine = self.can_refine();
        ui.horizontal_wrapped(|ui| {
            let enabled = self.selected.is_some() && !self.busy();
            let action = |title: &'static str, primary: bool| {
                if primary {
                    Button::new(RichText::new(tr(title)).color(INK).strong()).fill(ACCENT)
                } else {
                    Button::new(tr(title))
                }
            };
            let first = ui
                .add_enabled(enabled && !compare, action("First scan", !can_refine))
                .on_hover_text(tr(
                    "Start over with an exact value, inclusive interval or unknown value",
                ))
                .on_disabled_hover_text(if self.switching.is_some() {
                    tr("Switching process access mode")
                } else if compare {
                    tr("Choose Exact, Between or Unknown to start over.")
                } else {
                    tr("Select a game first")
                })
                .clicked();
            let next = ui
                .add_enabled(!self.busy() && can_refine, action("Next scan", can_refine))
                .on_hover_text(tr("Filter the previous results"))
                .clicked();
            if enabled
                && (first || next || (submit && !focus))
                && let Err(e) = self.start(first || !can_refine)
            {
                self.error = Some(crate::desktop::i18n::engine(&e));
            }
            if ui
                .add_enabled(
                    !self.history.is_empty() && !self.busy(),
                    Button::new(tr("Undo")),
                )
                .clicked()
            {
                self.restore(0);
            }
        });
        if self.unknown || self.mode == Mode::Between {
            ui.horizontal_wrapped(|ui| self.snapshot_limit(ui));
        }
        if let Some(set) = &self.results {
            ui.separator();
            ui.colored_label(
                MUTED,
                format!(
                    "{}{}   ·   {}",
                    tr(set.snapshot.kind().name()),
                    if set.snapshot.unaligned() {
                        tr(" · unaligned")
                    } else {
                        ""
                    },
                    set.label()
                ),
            );
            if set.snapshot.skipped_bytes > 0 {
                ui.small(localized_format!(
                    "{} bytes skipped",
                    "{} byte ignorati",
                    set.snapshot.skipped_bytes
                ));
            }
            if set.snapshot.lost > 0 {
                ui.small(localized_format!(
                    "{} inaccessible",
                    "{} inaccessibili",
                    set.snapshot.lost
                ));
            }
        }
        if self.job.is_some() {
            ui.ctx().request_repaint();
        }
    }
}
