//! Draft changes stay local until the user applies the entire entry.
use crate::desktop::i18n::tr;
use crate::desktop::{Editor, MUTED, kind_picker, primary};
use cheat_star::{Packed, ValueSettings, scan::Kind};
use eframe::egui::{self, Color32, Context, Ui};

pub struct Dialog {
    index: usize,
    value: ValueSettings,
    error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueMode {
    Standard,
    Aob,
    Binary,
}

impl Dialog {
    pub fn new(index: usize, value: ValueSettings) -> Self {
        Self {
            index,
            value,
            error: None,
        }
    }

    fn fields(&mut self, ui: &mut Ui) {
        let v = &mut self.value;
        let mut mode = match v.packed {
            None => ValueMode::Standard,
            Some(Packed::Bytes { .. }) => ValueMode::Aob,
            Some(Packed::Bits { .. }) => ValueMode::Binary,
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Format"));
            if ui
                .selectable_value(&mut mode, ValueMode::Standard, tr("Standard"))
                .changed()
            {
                v.packed = None;
            }
            if ui
                .selectable_value(&mut mode, ValueMode::Aob, tr("Array of byte"))
                .changed()
            {
                v.packed = Some(Packed::Bytes { size: 4, hex: true });
            }
            if ui
                .selectable_value(&mut mode, ValueMode::Binary, tr("Binary"))
                .changed()
            {
                v.packed = Some(Packed::Bits {
                    start: 0,
                    size: 1,
                    binary: true,
                });
            }
        });
        match &mut v.packed {
            None => {
                ui.horizontal(|ui| {
                    ui.label(tr("Type"));
                    let previous = v.kind;
                    kind_picker(ui, "entry-type", &mut v.kind, 188.);
                    if v.kind.text() {
                        if !previous.text() {
                            v.units = 16;
                        }
                        let utf16 = v.kind == Kind::Utf16;
                        ui.label(tr("Length"));
                        ui.add(
                            egui::DragValue::new(&mut v.units)
                                .range(1..=if utf16 { 2048 } else { 4096 }),
                        );
                        ui.small(if utf16 { tr("code units") } else { "bytes" });
                    }
                });
            }
            Some(Packed::Bytes { size, hex }) => {
                ui.horizontal(|ui| {
                    ui.label(tr("Length"));
                    *size = (*size).clamp(1, 4096);
                    ui.add(egui::DragValue::new(size).range(1..=4096));
                    ui.small("bytes");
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
        ui.horizontal(|ui| {
            ui.label(tr("Base address"));
            ui.add(
                egui::TextEdit::singleline(&mut v.address)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY)
                    .hint_text(tr("Hex address, module or symbol")),
            );
        });
        ui.separator();
        let mut added = false;
        ui.horizontal(|ui| {
            ui.strong(tr("Pointer chain"));
            if ui
                .add_enabled(v.steps.len() < 32, egui::Button::new(tr("Add offset")))
                .clicked()
            {
                v.steps.push("0".into());
                added = true;
            }
        });
        if v.steps.is_empty() {
            ui.colored_label(
                MUTED,
                tr("No extra reads. The base expression gives the final address."),
            );
            return;
        }
        ui.colored_label(
            MUTED,
            tr("Read each pointer, then add its offset. Use hex or #decimal."),
        );
        let count = v.steps.len();
        let mut change = None;
        egui::ScrollArea::vertical()
            .max_height(122.)
            .show(ui, |ui| {
                for (i, step) in v.steps.iter_mut().enumerate() {
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            ui.monospace(format!("{:2}", i + 1));
                            let field = ui.add(
                                egui::TextEdit::singleline(step)
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(160.)
                                    .hint_text(tr("e.g. 20, -10 or stride*2")),
                            );
                            if added && i + 1 == count {
                                field.scroll_to_me(None);
                            }
                            if ui.add_enabled(i > 0, egui::Button::new(tr("Up"))).clicked() {
                                change = Some((i, Some(i - 1)));
                            }
                            if ui
                                .add_enabled(i + 1 < count, egui::Button::new(tr("Down")))
                                .clicked()
                            {
                                change = Some((i, Some(i + 1)));
                            }
                            if ui.button(tr("Remove")).clicked() {
                                change = Some((i, None));
                            }
                        })
                    });
                }
            });
        if let Some((i, destination)) = change {
            if let Some(j) = destination {
                v.steps.swap(i, j);
            } else {
                v.steps.remove(i);
            }
        }
        if v.steps.len() <= 32 {
            let mut preview = "[".repeat(v.steps.len());
            preview.push_str(&v.address);
            for offset in &v.steps {
                preview.push(']');
                if !offset.trim().starts_with(['+', '-']) {
                    preview.push('+');
                }
                preview.push_str(offset.trim());
            }
            ui.add(egui::Label::new(egui::RichText::new(preview).monospace()).truncate());
        }
    }
}

impl Editor {
    pub fn draw_dialog(&mut self, ctx: &Context) {
        let Some(mut draft) = self.dialog.take() else {
            return;
        };
        let mut apply = false;
        let mut cancel = false;
        let response = egui::Modal::new("edit-entry".into()).show(ctx, |ui| {
            ui.set_width(460.);
            ui.heading(tr("Edit type & pointer"));
            draft.fields(ui);
            if let Some(message) = &draft.error {
                ui.colored_label(
                    Color32::LIGHT_RED,
                    crate::desktop::i18n::diagnostic(message),
                );
            }
            ui.separator();
            ui.horizontal(|ui| {
                apply = primary(ui, tr("Apply")).clicked();
                cancel = ui.button(tr("Cancel")).clicked();
            });
        });
        if apply {
            match self.table.configure(draft.index, draft.value.clone()) {
                Ok(old) => {
                    if let Some(old) = old {
                        self.organization.remember_value(draft.index, old);
                        self.watches.revalidate(&self.table);
                    }
                    ctx.request_repaint();
                    return;
                }
                Err(err) => draft.error = Some(err.to_string()),
            }
        }
        if !cancel && !response.should_close() {
            self.dialog = Some(draft);
        }
    }
}
