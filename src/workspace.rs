//! Shared dividers keep the result and address columns aligned.
use crate::desktop::{ACCENT, INK, SURFACE};
use eframe::egui::{Color32, CursorIcon, Rect, Sense, Ui, UiBuilder, pos2, vec2};

const GAP: f32 = 9.;
const SHORT: f32 = 40.;
const DEFAULT_HEIGHT: f32 = 0.46;
const DEFAULT_TOOLS: f32 = 354.;

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Workspace {
    fraction: f32,
    tools_width: f32,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            fraction: DEFAULT_HEIGHT,
            tools_width: DEFAULT_TOOLS,
        }
    }
}

pub struct Row {
    pub list: Ui,
    pub tools: Ui,
}

pub struct Panes {
    pub scan: Option<Row>,
    pub table: Row,
}

fn pane(ui: &mut Ui, name: &str, rect: Rect, tools: bool) -> Ui {
    ui.painter()
        .rect_filled(rect, 0., if tools { SURFACE } else { INK });
    let padding = if rect.height() <= SHORT {
        vec2(12., 7.)
    } else if rect.height() < 235. {
        vec2(9., 6.)
    } else {
        vec2(12., 10.)
    };
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(name)
            .max_rect(rect.shrink2(padding)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing = vec2(6., 5.);
    child.spacing_mut().button_padding = vec2(8., 5.);
    child.spacing_mut().interact_size.y = 26.;
    child
}

impl Workspace {
    pub fn validate(&mut self) {
        self.fraction = self.fraction.clamp(0.01, 0.99);
        self.tools_width = self.tools_width.clamp(280., 530.);
    }
    /// With `short`, the results take one line above a taller table.
    pub fn panes(&mut self, ui: &mut Ui, scanner: bool, short: bool) -> Panes {
        let area = ui.available_rect_before_wrap();
        let size = (area.size() - vec2(GAP, GAP)).max(vec2(1., 1.));
        let max_width = (size.x - 392.).clamp(280., 530.);
        let min_width = 302_f32.min(max_width);
        let min_height = 168_f32.min(size.y * 0.47);
        let mut x = area.right() - self.tools_width.clamp(min_width, max_width) - GAP;
        let mut y = area.top() + (size.y * self.fraction).clamp(min_height, size.y - min_height);
        let column = Rect::from_min_size(pos2(x, area.top()), vec2(GAP, area.height()));
        let left = if short { x } else { area.left() };
        let row = Rect::from_min_max(pos2(left, y), pos2(area.right(), y + GAP));
        let v = ui
            .interact(column, ui.id().with("tools-width"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::ResizeHorizontal);
        if v.double_clicked() {
            self.tools_width = DEFAULT_TOOLS;
        } else if v.dragged() {
            self.tools_width = (self.tools_width.clamp(min_width, max_width) - v.drag_delta().x)
                .clamp(min_width, max_width);
        }
        x = area.right() - self.tools_width.clamp(min_width, max_width) - GAP;
        let mut hot = false;
        if scanner {
            let h = ui
                .interact(row, ui.id().with("scan-height"), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::ResizeVertical);
            if h.double_clicked() {
                self.fraction = DEFAULT_HEIGHT;
            } else if h.dragged() && size.y > 0. {
                self.fraction = (y - area.top() + h.drag_delta().y)
                    .clamp(min_height, size.y - min_height)
                    / size.y;
            }
            hot = h.hovered() || h.dragged();
            y = area.top() + (size.y * self.fraction).clamp(min_height, size.y - min_height);
        }
        let grip = |rect: Rect, active: bool, vertical: bool| {
            ui.painter()
                .rect_filled(rect, 0., Color32::from_rgb(12, 18, 26));
            let handle = if vertical {
                vec2(3., 46.)
            } else {
                vec2(46., 3.)
            };
            ui.painter().rect_filled(
                Rect::from_center_size(
                    if vertical {
                        pos2(rect.center().x, rect.top() + rect.height() * 0.22)
                    } else {
                        rect.center()
                    },
                    handle,
                ),
                2.,
                if active {
                    ACCENT
                } else {
                    Color32::from_rgb(77, 94, 115)
                },
            );
        };
        grip(
            column.translate(vec2(x - column.left(), 0.)),
            v.dragged() || v.hovered(),
            true,
        );
        if scanner {
            grip(row.translate(vec2(0., y - row.top())), hot, false);
        }
        let line = area.top() + SHORT;
        let split = if short { line } else { y };
        if scanner && short {
            // The divider of the tools ends at their edge.
            let gap = Rect::from_min_max(pos2(area.left(), line), pos2(x, line + 1.));
            ui.painter().rect_filled(gap, 0., SURFACE);
        }
        let mut make = |top: [f32; 2], bottom: [f32; 2], list: &str, tools: &str| Row {
            list: pane(
                ui,
                list,
                Rect::from_min_max(pos2(area.left(), top[0]), pos2(x, bottom[0])),
                false,
            ),
            tools: pane(
                ui,
                tools,
                Rect::from_min_max(pos2(x + GAP, top[1]), pos2(area.right(), bottom[1])),
                true,
            ),
        };
        let scan = scanner.then(|| make([area.top(); 2], [split, y], "results", "scan-controls"));
        let table = make(
            if scanner {
                [split + if short { 1. } else { GAP }, y + GAP]
            } else {
                [area.top(); 2]
            },
            [area.bottom(); 2],
            "entries",
            "inspector",
        );
        ui.advance_cursor_after_rect(area);
        Panes { scan, table }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, Event, PointerButton, Pos2, RawInput};

    #[test]
    fn dragging_dividers_resizes_both_sides_and_double_click_resets() {
        let ctx = Context::default();
        let mut workspace = Workspace::default();
        let mut frame = |events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1110., 720.))),
                predicted_dt: 0.08,
                events,
                ..Default::default()
            };
            let mut cells = [Rect::NOTHING; 4];
            let mut output = ctx.run_ui(input, |ui| {
                let panes = workspace.panes(ui, true, false);
                let top = panes.scan.unwrap();
                cells = [
                    top.list.max_rect(),
                    top.tools.max_rect(),
                    panes.table.list.max_rect(),
                    panes.table.tools.max_rect(),
                ];
            });
            output.textures_delta.clear();
            cells
        };
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let original = frame(vec![]);
        let x = (original[0].right() + original[1].left()) / 2.;
        let y = (original[0].bottom() + original[2].top()) / 2.;
        for (start, delta) in [
            (pos2(x, 120.), vec2(-40., 0.)),
            (pos2(130., y), vec2(0., 40.)),
        ] {
            let end = start + delta;
            frame(vec![Event::PointerMoved(start)]);
            frame(vec![button(start, true)]);
            frame(vec![Event::PointerMoved(end)]);
            let moved = frame(vec![button(end, false)]);
            for (prev, new) in original.iter().zip(moved) {
                assert!((new.center().distance(prev.center() + delta * 0.5)) < 1.);
            }
            for _ in 0..2 {
                frame(vec![button(end, true)]);
                frame(vec![button(end, false)]);
            }
            assert_eq!(frame(vec![]), original);
        }
    }
}
