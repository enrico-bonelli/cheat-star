//! Only paint the visible rows. Address, offset, hex and ASCII share one hit test.
use super::*;

const H: f32 = 19.;
const ADDR: f32 = 124.;
const HEX: f32 = 189.;
const CELL: f32 = 22.;
const ASCII: f32 = 562.;
const CHAR: f32 = 8.5;

#[derive(Default)]
pub(super) struct Action {
    pub selected: Option<u64>,
    pub add: bool,
    pub byte: bool,
    pub value: bool,
    pub copy: bool,
}

fn cell(x: f32, col: usize, ascii: bool) -> f32 {
    if ascii {
        x + ASCII + CHAR * (col as f32 + 0.5)
    } else {
        x + HEX + CELL * (col as f32 + 0.5) + if col >= 8 { 8. } else { 0. }
    }
}

fn column(x: f32) -> Option<usize> {
    if (0.0..ADDR).contains(&x) {
        return Some(0);
    }
    (0..ROW_BYTES).find(|&col| {
        (x - cell(0., col, false)).abs() < CELL / 2. || (x - cell(0., col, true)).abs() < CHAR / 2.
    })
}

fn label(p: &egui::Painter, x: f32, y: f32, text: impl ToString, color: Color32) {
    p.text(
        pos2(x, y),
        Align2::CENTER_CENTER,
        text.to_string(),
        FontId::monospace(12.5),
        color,
    );
}

pub(super) struct Grid<'a> {
    pub page: &'a MemoryPage,
    pub old: Option<&'a MemoryPage>,
    pub origin: u64,
    pub at: u64,
    pub width: usize,
    pub writable: bool,
    pub reveal: bool,
    pub footer_height: f32,
}

impl Grid<'_> {
    pub fn draw(&self, ui: &mut Ui) -> Action {
        let mut action = Action::default();
        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), H), Sense::hover());
        let p = ui.painter_at(header);
        let x = header.left();
        let y = header.center().y;
        label(&p, x + ADDR / 2., y, tr("Address"), MUTED);
        label(&p, x + (ADDR + HEX) / 2., y, tr("Offset"), MUTED);
        label(&p, x + ASCII + CHAR * 8., y, "ASCII", MUTED);
        for col in 0..ROW_BYTES {
            label(&p, cell(x, col, false), y, format!("{col:02X}"), MUTED);
        }
        let scroll_h = (ui.available_height() - self.footer_height).max(6. * H);
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("memory-bytes")
            .auto_shrink([false, false])
            .min_scrolled_height(scroll_h)
            .max_height(scroll_h);
        if self.reveal {
            let row = self.at.saturating_sub(self.page.start()) as usize / ROW_BYTES;
            scroll = scroll.vertical_scroll_offset(row.saturating_sub(3) as f32 * H);
        }
        let rows = self.page.size() / ROW_BYTES;
        scroll.show_viewport(ui, |ui, view| {
            let active = self.width > 0;
            let (area, response) = ui.allocate_exact_size(
                vec2(ui.available_width(), H * rows as f32),
                if active {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            let painter = ui.painter_at(area);
            let x = area.left();
            painter.rect_filled(area, 4., INK);
            let hover = response.hover_pos().filter(|_| active).and_then(|pos| {
                let col = column(pos.x - x)?;
                let row = ((pos.y - area.top()) / H) as usize;
                (row < rows).then(|| self.page.start() + (row * ROW_BYTES + col) as u64)
            });
            if let Some(at) = hover
                && (response.clicked() || response.secondary_clicked())
            {
                response.request_focus();
                action.selected = Some(at);
                action.add = response.double_clicked() && at == self.at;
            }
            if active {
                if response.has_focus()
                    && ui.input(|i| {
                        i.events.iter().any(|e| matches!(e, egui::Event::Copy))
                            || i.modifiers.command && i.key_pressed(Key::C)
                    })
                {
                    action.copy = true;
                }
                response.context_menu(|ui| {
                    let at = action.selected.unwrap_or(self.at);
                    ui.strong(format!("{at:016X}"));
                    if ui.button(tr("Copy address")).clicked() {
                        action.copy = true;
                        ui.close();
                    }
                    if ui
                        .add_enabled(
                            self.page.byte(at).is_some(),
                            egui::Button::new(tr("Add address…")),
                        )
                        .clicked()
                    {
                        action.add = true;
                        ui.close();
                    }
                    if self.writable && self.page.byte(at).is_some() {
                        if ui.button(tr("Edit byte · F2")).clicked() {
                            action.byte = true;
                            ui.close();
                        }
                        if ui.button(tr("Change value")).clicked() {
                            action.value = true;
                            ui.close();
                        }
                    }
                });
            }
            let first = (view.top() / H).floor() as usize;
            let end = ((view.bottom() / H).ceil() as usize).min(rows);
            for row in first..end {
                let base = self.page.start() + (row * ROW_BYTES) as u64;
                let top = area.top() + H * row as f32;
                let y = top + H / 2.;
                let current = active && (base..base + ROW_BYTES as u64).contains(&self.at);
                if current || row % 2 == 0 {
                    painter.rect_filled(
                        egui::Rect::from_min_size(pos2(x, top), vec2(area.width(), H)),
                        0.,
                        if current {
                            Color32::from_rgb(27, 54, 63)
                        } else {
                            SURFACE
                        },
                    );
                }
                label(
                    &painter,
                    x + ADDR / 2.,
                    y,
                    format!("{base:016X}"),
                    if current { ACCENT } else { MUTED },
                );
                let offset = if base >= self.origin {
                    format!("+{:X}", base - self.origin)
                } else {
                    format!("-{:X}", self.origin - base)
                };
                let clip = egui::Rect::from_min_size(pos2(x + ADDR, top), vec2(HEX - ADDR, H));
                label(
                    &painter.with_clip_rect(clip),
                    x + (ADDR + HEX) / 2.,
                    y,
                    offset,
                    MUTED,
                );
                for col in 0..ROW_BYTES {
                    let address = base + col as u64;
                    let head = active && self.at == address;
                    let selected = address
                        .checked_sub(self.at)
                        .is_some_and(|n| n < self.width as u64);
                    let hex =
                        egui::Rect::from_center_size(pos2(cell(x, col, false), y), vec2(CELL, H));
                    let ascii =
                        egui::Rect::from_center_size(pos2(cell(x, col, true), y), vec2(CHAR, H));
                    if hover == Some(address) || selected {
                        let fill = if head {
                            ACCENT
                        } else {
                            Color32::from_rgb(38, 84, 89)
                        };
                        painter.rect_filled(hex, 2., fill);
                        painter.rect_filled(ascii, 1., fill);
                    }
                    let byte = self.page.byte(address);
                    let changed = self
                        .old
                        .is_some_and(|old| self.page.changed_since(old, address));
                    let color = if head {
                        INK
                    } else if changed {
                        CHANGED
                    } else if byte.is_none() {
                        MUTED
                    } else {
                        TEXT
                    };
                    if changed {
                        painter
                            .line_segment([hex.left_bottom(), hex.right_bottom()], (2., CHANGED));
                    }
                    let character = match byte {
                        Some(b @ 32..=126) => char::from(b),
                        Some(_) => '.',
                        None => '?',
                    };
                    label(
                        &painter,
                        hex.center().x,
                        y,
                        byte.map_or_else(|| "??".into(), |b| format!("{b:02X}")),
                        color,
                    );
                    label(&painter, ascii.center().x, y, character, color);
                }
            }
        });
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn address_and_both_byte_columns_hit_the_expected_location() {
        assert_eq!(column(30.), Some(0));
        assert_eq!(column(155.), None);
        for col in 0..ROW_BYTES {
            for ascii in [false, true] {
                assert_eq!(column(cell(0., col, ascii)), Some(col));
            }
        }
        assert_eq!(column(HEX + 8. * CELL + 4.), None);
    }
}
