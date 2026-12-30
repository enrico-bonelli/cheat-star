//! Asynchronous x86/x86-64 disassembly view inside the memory browser.
use super::*;
use cheat_star::{
    compat::InjectionKind,
    scan::{Instruction, format_ce_disassembly},
};

pub(super) const COUNT: usize = 64;
const MAX_HISTORY: usize = 64;
const H: f32 = 20.;
const ADDR_W: f32 = 132.;
const BYTES_W: f32 = 176.;

fn instruction_column_width(total_width: f32) -> f32 {
    let remaining = (total_width - ADDR_W - BYTES_W).max(160.);
    (remaining * 0.56).max(160.)
}

pub(super) enum Event {
    Select(u64),
    Follow(u64),
    Back,
    FindAccessedAddresses(u64),
    Breakpoint(u64),
    GenerateTemplate {
        address: u64,
        kind: InjectionKind,
    },
    Nop {
        address: u64,
        expected: Vec<u8>,
    },
    Assemble {
        address: u64,
        expected: Vec<u8>,
        text: String,
    },
}

#[derive(Default)]
pub(super) struct View {
    pending: super::super::sampling::Pending<Vec<Instruction>>,
    start: u64,
    pub(super) instructions: Option<Vec<Instruction>>,
    pub(super) history: Vec<(u64, Vec<u64>)>,
    pub(super) pages: Vec<u64>,
    pub(super) reselect: bool,
    pub(super) last: Option<Instant>,
    pub(super) assemble_input: String,
}

impl View {
    pub(super) fn invalidate(&mut self) {
        self.pending.invalidate();
        self.last = None;
    }

    pub(super) fn clear_sample(&mut self) {
        self.invalidate();
        self.instructions = None;
        self.assemble_input.clear();
    }

    pub(super) fn reset(&mut self) {
        self.clear_sample();
        self.history.clear();
        self.pages.clear();
        self.reselect = false;
    }

    pub(super) fn remember<T: PartialEq>(stack: &mut Vec<T>, entry: T) {
        if stack.last() != Some(&entry) {
            if stack.len() >= MAX_HISTORY {
                stack.remove(0);
            }
            stack.push(entry);
        }
    }

    pub(super) fn next_page_start(&self, current_start: u64) -> Option<u64> {
        if self.start != current_start || self.last.is_none() {
            return None;
        }
        let last = self.instructions.as_ref()?.last()?;
        last.address
            .checked_add(last.bytes.len() as u64)
            .filter(|at| *at < MAX_END)
    }

    #[cfg(test)]
    pub(super) fn is_loaded_for(&self, start: u64) -> bool {
        self.start == start && self.last.is_some() && self.instructions.is_some()
    }

    #[cfg(test)]
    pub(super) fn seed(&mut self, start: u64, instructions: Vec<Instruction>) {
        self.start = start;
        self.instructions = Some(instructions);
        self.last = Some(Instant::now());
    }

    pub(super) fn refresh(
        &mut self,
        ctx: &Context,
        session: &std::sync::Arc<Session>,
        start: u64,
        selected: Option<u64>,
        paused: bool,
    ) -> Option<Result<(), String>> {
        if self.last.is_none_or(|t| !paused && t.elapsed() >= INTERVAL) {
            let result = self.pending.poll(ctx, || {
                let session = session.clone();
                move || session.disassemble(start, COUNT)
            })?;
            self.last = Some(Instant::now());
            if !paused {
                ctx.request_repaint_after(INTERVAL);
            }
            return Some(match result {
                Ok(instructions) => {
                    if session.is_writable()
                        && self.start == start
                        && let Some(at) = selected
                        && let Some(old) = self
                            .instructions
                            .as_ref()
                            .and_then(|rows| rows.iter().find(|row| row.address == at))
                        && !instructions.iter().any(|row| {
                            row.address == at && row.bytes == old.bytes && row.valid == old.valid
                        })
                    {
                        self.reselect = true;
                        self.assemble_input.clear();
                    }
                    self.start = start;
                    self.instructions = Some(instructions);
                    Ok(())
                }
                Err(err) => {
                    self.instructions = None;
                    self.assemble_input.clear();
                    let err = crate::desktop::i18n::engine(&err);
                    Err(localized_format!(
                        "Read stopped. {err:#}",
                        "Lettura interrotta. {err:#}"
                    ))
                }
            });
        }
        if !paused && let Some(t) = self.last {
            ctx.request_repaint_after(INTERVAL.saturating_sub(t.elapsed()));
        }
        None
    }

    pub(super) fn draw(
        &mut self,
        ui: &mut Ui,
        start: u64,
        selected: Option<u64>,
        writable: bool,
        note: Option<&str>,
        has_error: bool,
    ) -> Option<Event> {
        // Keep navigation independent of the last asynchronous read.
        if !self.history.is_empty() && ui.button(tr("Back")).clicked() {
            return Some(Event::Back);
        }
        let Some(at) = selected else {
            if !has_error {
                ui.label(tr(
                    "Enter a hexadecimal address or right-click a scan result or table row and choose Browse memory.",
                ));
            }
            return None;
        };
        let Some(insns) = &self.instructions else {
            if !has_error {
                ui.spinner();
            }
            return None;
        };
        let stale = self.start != start || self.last.is_none();
        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), H), Sense::hover());
        let text_w = instruction_column_width(header.width());
        let hp = ui.painter_at(header);
        let hx = header.left();
        let hy = header.center().y;
        draw_cell(&hp, hx + 6., ADDR_W - 8., hy, tr("Address"), MUTED);
        draw_cell(&hp, hx + ADDR_W + 4., BYTES_W - 8., hy, tr("Bytes"), MUTED);
        draw_cell(
            &hp,
            hx + ADDR_W + BYTES_W + 4.,
            text_w - 8.,
            hy,
            tr("Instruction"),
            MUTED,
        );
        let sym_x = hx + ADDR_W + BYTES_W + text_w + 4.;
        let sym_w = (header.right() - sym_x - 4.).max(40.);
        draw_cell(&hp, sym_x, sym_w, hy, tr("Target / Symbol"), MUTED);

        let footer_h = if stale {
            if has_error { 64. } else { 32. }
        } else {
            let status_h = if self.reselect && has_error { 56. } else { 40. };
            5. + 31. + if writable { 31. } else { 0. } + status_h
        };
        let scroll_h = (ui.available_height() - footer_h).max(6. * H);
        let mut event = None;
        let scroll = egui::ScrollArea::vertical()
            .id_salt("memory-disasm")
            .auto_shrink([false, false])
            .min_scrolled_height(scroll_h)
            .max_height(scroll_h);
        scroll.show(ui, |ui| {
            if insns.is_empty() {
                ui.label(tr("No instructions decoded at this address."));
                return;
            }
            for (idx, insn) in insns.iter().enumerate() {
                let (rect, response) = ui.allocate_exact_size(
                    vec2(ui.available_width(), H),
                    if stale {
                        Sense::hover()
                    } else {
                        Sense::click()
                    },
                );
                let painter = ui.painter_at(rect);
                let is_selected = !stale && insn.address == at;
                let bg = if is_selected {
                    Color32::from_rgb(27, 54, 63)
                } else if response.hovered() && !stale {
                    Color32::from_rgb(33, 44, 52)
                } else if idx % 2 == 0 {
                    SURFACE
                } else {
                    INK
                };
                painter.rect_filled(rect, 0., bg);
                let x = rect.left();
                let y = rect.center().y;
                draw_cell(
                    &painter,
                    x + 6.,
                    ADDR_W - 8.,
                    y,
                    &format!("{:016X}", insn.address),
                    if is_selected { ACCENT } else { MUTED },
                );
                draw_cell(&painter, x + ADDR_W + 4., BYTES_W - 8., y, &insn.hex, TEXT);
                draw_cell(
                    &painter,
                    x + ADDR_W + BYTES_W + 4.,
                    text_w - 8.,
                    y,
                    &insn.text,
                    if !insn.valid {
                        Color32::LIGHT_RED
                    } else if is_selected {
                        ACCENT
                    } else {
                        TEXT
                    },
                );
                let target_text = match (&insn.symbol, insn.branch_target) {
                    (Some(sym), _) => sym.clone(),
                    (None, Some(target)) => format!("{target:X}"),
                    (None, None) => String::new(),
                };
                if !target_text.is_empty() {
                    let sx = x + ADDR_W + BYTES_W + text_w + 4.;
                    let sw = (rect.right() - sx - 4.).max(40.);
                    draw_cell(&painter, sx, sw, y, &target_text, CHANGED);
                }
                let response = response.on_hover_ui(|ui| {
                    if !insn.valid {
                        ui.colored_label(Color32::LIGHT_RED, tr("Invalid instruction"));
                    }
                    ui.monospace(format_ce_disassembly(insn));
                });
                if !stale {
                    if response.double_clicked()
                        && let Some(target) = insn.branch_target
                    {
                        event = Some(Event::Follow(target));
                    } else if response.clicked() {
                        event = Some(Event::Select(insn.address));
                    }
                    if insn.valid {
                        response.context_menu(|ui| {
                            if ui
                                .button(tr("Find out what addresses this instruction accesses"))
                                .clicked()
                            {
                                event = Some(Event::FindAccessedAddresses(insn.address));
                                ui.close();
                            }
                            if ui.button(tr("Set breakpoint")).clicked() {
                                event = Some(Event::Breakpoint(insn.address));
                                ui.close();
                            }
                            if ui.button(tr("AOB Injection template")).clicked() {
                                event = Some(Event::GenerateTemplate {
                                    address: insn.address,
                                    kind: InjectionKind::Aob,
                                });
                                ui.close();
                            }
                            if ui.button(tr("Code Injection template")).clicked() {
                                event = Some(Event::GenerateTemplate {
                                    address: insn.address,
                                    kind: InjectionKind::Code,
                                });
                                ui.close();
                            }
                            ui.separator();
                            if let Some(target) = insn.branch_target
                                && ui.button(tr("Follow target")).clicked()
                            {
                                event = Some(Event::Follow(target));
                                ui.close();
                            }
                            if ui.button(tr("Copy instruction")).clicked() {
                                ui.ctx().copy_text(format_ce_disassembly(insn));
                                ui.close();
                            }
                            if ui.button(tr("Copy bytes")).clicked() {
                                ui.ctx().copy_text(insn.hex.clone());
                                ui.close();
                            }
                        });
                    }
                }
            }
        });

        if stale {
            ui.spinner();
            return None;
        }

        let current = insns.iter().find(|i| i.address == at).cloned();
        let editable = current
            .as_ref()
            .filter(|i| i.valid && !self.reselect && (1..=15).contains(&i.bytes.len()));
        ui.horizontal_wrapped(|ui| {
            let target = current.as_ref().and_then(|i| i.branch_target);
            if ui
                .add_enabled(target.is_some(), egui::Button::new(tr("Follow target")))
                .clicked()
                && let Some(target) = target
            {
                event = Some(Event::Follow(target));
            }
            if ui
                .add_enabled(current.is_some(), egui::Button::new(tr("Copy instruction")))
                .clicked()
                && let Some(insn) = current.as_ref()
            {
                ui.ctx().copy_text(format_ce_disassembly(insn));
            }
            if ui
                .add_enabled(current.is_some(), egui::Button::new(tr("Copy bytes")))
                .clicked()
                && let Some(insn) = current.as_ref()
            {
                ui.ctx().copy_text(insn.hex.clone());
            }
            if ui
                .add_enabled(
                    current.as_ref().is_some_and(|i| i.valid),
                    egui::Button::new(tr("Find accessed addresses")),
                )
                .on_hover_text(tr("Find out what addresses this instruction accesses"))
                .clicked()
                && let Some(insn) = current.as_ref()
            {
                event = Some(Event::FindAccessedAddresses(insn.address));
            }
            if ui
                .add_enabled(
                    current.as_ref().is_some_and(|i| i.valid),
                    egui::Button::new(tr("Breakpoint")),
                )
                .on_hover_text(tr(
                    "Pause the game when it reaches this instruction, and go on step by step",
                ))
                .clicked()
                && let Some(insn) = current.as_ref()
            {
                event = Some(Event::Breakpoint(insn.address));
            }
            if ui
                .add_enabled(
                    current.as_ref().is_some_and(|i| i.valid),
                    egui::Button::new(tr("AOB Injection")),
                )
                .on_hover_text(tr(
                    "Generate a unique AOB Injection Auto Assembler template in the Script Editor",
                ))
                .clicked()
                && let Some(insn) = current.as_ref()
            {
                event = Some(Event::GenerateTemplate {
                    address: insn.address,
                    kind: InjectionKind::Aob,
                });
            }
            if writable
                && ui
                    .add_enabled(editable.is_some(), egui::Button::new(tr("NOP instruction")))
                    .on_hover_text(tr("Replace the selected instruction bytes with 0x90 (NOP)"))
                    .clicked()
                && let Some(insn) = editable
            {
                event = Some(Event::Nop {
                    address: insn.address,
                    expected: insn.bytes.clone(),
                });
            }
        });

        if writable {
            ui.horizontal(|ui| {
                let input_w = (ui.available_width() - 120.).clamp(220., 480.);
                let field = ui.add_enabled(
                    editable.is_some(),
                    egui::TextEdit::singleline(&mut self.assemble_input)
                        .font(egui::TextStyle::Monospace)
                        .desired_width(input_w)
                        .hint_text(tr("e.g. mov eax, 1")),
                );
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let ready = editable.is_some() && !self.assemble_input.trim().is_empty();
                if (ui
                    .add_enabled(ready, egui::Button::new(tr("Assemble")))
                    .on_hover_text(tr(
                        "Assemble replacement instruction (shorter code is NOP-padded)",
                    ))
                    .clicked()
                    || (ready && enter))
                    && event.is_none()
                    && let Some(insn) = editable
                {
                    event = Some(Event::Assemble {
                        address: insn.address,
                        expected: insn.bytes.clone(),
                        text: self.assemble_input.trim().to_owned(),
                    });
                }
            });
        }

        if self.reselect {
            ui.colored_label(
                CHANGED,
                tr("Instruction changed. Select it again before writing."),
            );
        } else if !has_error {
            ui.horizontal_wrapped(|ui| {
                if let Some(note) = note {
                    ui.colored_label(ACCENT, note);
                }
                ui.small(tr(
                    "Click an instruction to select it. Follow jumps or calls with Follow target.",
                ));
            });
        }
        event
    }
}

pub(super) fn draw_cell(p: &egui::Painter, x: f32, w: f32, y: f32, text: &str, color: Color32) {
    let clip = egui::Rect::from_min_size(pos2(x, y - H / 2.), vec2(w, H));
    p.with_clip_rect(clip).text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        text,
        FontId::monospace(12.5),
        color,
    );
}
