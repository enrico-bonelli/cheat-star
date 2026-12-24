use super::{ACCENT, MUTED, Page, Table, tr};
use cheat_star::compat::{Link, Report, Target};
use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, StrokeKind, Ui, pos2, vec2};

const BLUE: Color32 = Color32::from_rgb(129, 188, 254);
const GOLD: Color32 = Color32::from_rgb(249, 201, 111);
const PER_PAGE: usize = 4;

#[derive(Default)]
pub(super) struct View {
    selected: Option<Target>,
    pages: [usize; 2],
}

impl View {
    pub(super) fn select(&mut self, key: &Target) {
        self.selected = Some(key.clone());
        self.pages = [0; 2];
    }
}

fn entry_name(table: &Table, entry: Option<usize>) -> String {
    entry.map_or_else(
        || tr("Table Lua").to_owned(),
        |i| {
            let row = &table.entries[i];
            format!("#{}  {}", row.id, row.description.value)
        },
    )
}

fn tag(call: &cheat_star::compat::LuaCall) -> String {
    let section = if call.disabling { " · [DISABLE]" } else { "" };
    format!("{} · L{}{section}", call.action.name(), call.line)
}

fn edge(ui: &Ui, from: egui::Pos2, to: egui::Pos2, color: Color32) {
    let mid = (from.x + to.x) * 0.5;
    let tip = to - vec2(5., 0.);
    ui.painter()
        .add(egui::epaint::CubicBezierShape::from_points_stroke(
            [from, pos2(mid, from.y), pos2(mid, to.y), tip],
            false,
            Color32::TRANSPARENT,
            (1.5, color.gamma_multiply(0.75)),
        ));
    ui.painter().add(egui::Shape::convex_polygon(
        vec![tip - vec2(0., 3.5), to, tip + vec2(0., 3.5)],
        color,
        egui::Stroke::NONE,
    ));
}

fn node(
    ui: &mut Ui,
    rect: Rect,
    title: &str,
    subtitle: &str,
    color: Color32,
    active: bool,
) -> bool {
    let response = ui.interact(
        rect,
        ui.next_auto_id(),
        if active {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    ui.skip_ahead_auto_ids(1);
    let hover = active && response.hovered();
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        7.,
        if hover {
            Color32::from_rgb(44, 63, 80)
        } else {
            crate::desktop::SURFACE
        },
    );
    painter.rect_stroke(
        rect,
        7.,
        (
            if hover { 2. } else { 1. },
            color.gamma_multiply(if hover { 1. } else { 0.6 }),
        ),
        StrokeKind::Inside,
    );
    let painter = ui.painter_at(rect.shrink(5.));
    for (dy, text, size, ink) in [
        (-8., title, 13., crate::desktop::TEXT),
        (9., subtitle, 11., color),
    ] {
        let mut job = egui::text::LayoutJob::simple_singleline(
            text.replace(['\n', '\r'], " "),
            FontId::proportional(size),
            ink,
        );
        job.wrap.max_width = rect.width() - 14.;
        job.wrap.max_rows = 1;
        let galley = painter.layout_job(job);
        let at = rect.center() + vec2(0., dy) - galley.size() * 0.5;
        painter.galley(at, galley, ink);
    }
    let response = response.on_hover_text(format!("{title}\n{subtitle}"));
    active
        && response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
}

fn page(ui: &mut Ui, label: &str, count: usize, page: &mut usize) {
    let pages = count.div_ceil(PER_PAGE);
    ui.horizontal(|ui| {
        ui.strong(format!("{label} · {count}"));
        if pages > 1 {
            if ui.small_button("‹").clicked() {
                *page = (*page + pages - 1) % pages;
            }
            ui.monospace(format!("{}/{}", *page + 1, pages));
            if ui.small_button("›").clicked() {
                *page = (*page + 1) % pages;
            }
        }
    });
}

fn endpoint(report: &Report, table: &Table, link: Link, left: bool) -> (String, String) {
    match link {
        Link::Entry(i) => (
            entry_name(table, Some(i)),
            if left {
                "Auto Assembler".into()
            } else {
                table.entries[i].kind.clone()
            },
        ),
        Link::Definition(i) => (
            tr("Table definition").into(),
            report.symbols[i].definition.clone().unwrap_or_default(),
        ),
        Link::Lua(i) => {
            let call = &report.lua.calls[i];
            (entry_name(table, call.entry), tag(call))
        }
    }
}

impl super::Dialog {
    pub(super) fn show_target(&mut self, key: &Target) {
        self.page = Page::Graph;
        self.graph.select(key);
        self.query.clear();
    }

    pub(super) fn lua_list(&mut self, ui: &mut Ui, table: &Table) -> Option<usize> {
        let index = &self.report.lua;
        let skipped = index.skipped;
        let total = index.calls.len();
        ui.horizontal_wrapped(|ui| {
            ui.small(localized_format!(
                "Literal calls · {total}     Skipped arguments · {skipped}",
                "Chiamate con valori espliciti · {total}     Argomenti ignorati · {skipped}"
            ));
            if index.partial {
                ui.colored_label(GOLD, tr("Partial index"));
            }
        });
        ui.small(tr(
            "Select the source for a preview or the target for the graph.",
        ));
        let query = self.query.trim().to_lowercase();
        let mut indices = Vec::new();
        let mut start = 0;
        // Calls from one script are contiguous. Avoid scanning a long
        // description for every reference in the same source.
        for group in index.calls.chunk_by(|a, b| a.entry == b.entry) {
            let source_matches = query.is_empty()
                || group[0].entry.map_or_else(
                    || tr("Table Lua").to_lowercase().contains(&query),
                    |j| table.entries[j].matches(&query),
                );
            for (offset, call) in group.iter().enumerate() {
                if source_matches
                    || tag(call).to_lowercase().contains(&query)
                    || call.target.label().contains(&query)
                {
                    indices.push(start + offset);
                }
            }
            start += group.len();
        }
        if indices.is_empty() {
            ui.weak(tr("No matching literal calls."));
        }
        let mut go = None;
        let mut target = None;
        egui::ScrollArea::vertical()
            .id_salt(("lua-list", &query))
            .auto_shrink([false, false])
            .max_height(207.)
            .show_rows(ui, 26., indices.len(), |ui, range| {
                for &i in &indices[range] {
                    let call = &index.calls[i];
                    let source = entry_name(table, call.entry);
                    let name = call.target.label();
                    let action = tag(call);
                    ui.horizontal(|ui| {
                        if ui
                            .add_sized([201., 26.], egui::Button::new(&source).truncate())
                            .on_hover_text(&source)
                            .clicked()
                        {
                            go = call.entry;
                            self.open_lua = go.is_none();
                        }
                        ui.add_sized(
                            [235., 26.],
                            egui::Label::new(
                                egui::RichText::new(&action).color(if call.disabling {
                                    GOLD
                                } else {
                                    MUTED
                                }),
                            )
                            .truncate(),
                        )
                        .on_hover_text(action);
                        if ui
                            .add_sized([180., 26.], egui::Button::new(&name).truncate())
                            .on_hover_text(name)
                            .clicked()
                        {
                            target = Some(call.target.clone());
                        }
                    });
                }
            });
        if let Some(key) = target {
            self.show_target(&key);
        }
        go
    }

    pub(super) fn graph_panel(&mut self, ui: &mut Ui, table: &Table) -> Option<usize> {
        let query = self.query.trim().to_ascii_lowercase();
        let graph = &self.report.graph;
        let keys: Vec<_> = graph
            .keys()
            .filter(|k| query.is_empty() || k.label().contains(&query))
            .collect();
        if keys.is_empty() {
            ui.weak(tr("No matching symbols or IDs."));
            return None;
        }
        let view = &mut self.graph;
        let mut pos = view
            .selected
            .as_ref()
            .and_then(|k| keys.binary_search(&k).ok())
            .unwrap_or_else(|| {
                keys.iter()
                    .position(|k| !graph[*k].sources.is_empty() && !graph[*k].uses.is_empty())
                    .unwrap_or(0)
            });
        ui.horizontal(|ui| {
            if ui
                .add_enabled(keys.len() > 1, egui::Button::new(tr("Prev")))
                .clicked()
            {
                pos = (pos + keys.len() - 1) % keys.len();
            }
            egui::ComboBox::from_id_salt("graph-target")
                .width(208.)
                .truncate()
                .selected_text(keys[pos].label())
                .show_ui(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(180.).show_rows(
                        ui,
                        24.,
                        keys.len(),
                        |ui, range| {
                            for i in range {
                                if ui
                                    .add_sized(
                                        [202., 24.],
                                        egui::Button::selectable(pos == i, keys[i].label())
                                            .truncate(),
                                    )
                                    .clicked()
                                {
                                    pos = i;
                                    ui.close();
                                }
                            }
                        },
                    );
                });
            if ui
                .add_enabled(keys.len() > 1, egui::Button::new(tr("Next")))
                .clicked()
            {
                pos = (pos + 1) % keys.len();
            }
            ui.monospace(format!("{} / {}", pos + 1, keys.len()));
            ui.small(tr("Static links · No execution"));
        });
        let key = keys[pos];
        if view.selected.as_ref() != Some(key) {
            view.select(key);
        }
        let links = &graph[key];
        let record = matches!(key, Target::Record(_));
        ui.columns(2, |cols| {
            page(
                &mut cols[0],
                tr("Sources"),
                links.sources.len(),
                &mut view.pages[0],
            );
            page(
                &mut cols[1],
                if record { tr("Entries") } else { tr("Uses") },
                links.uses.len(),
                &mut view.pages[1],
            );
        });
        let (canvas, _) = ui.allocate_exact_size(vec2(ui.available_width(), 205.), Sense::hover());
        ui.painter().rect_filled(canvas, 8., crate::desktop::INK);
        let center = Rect::from_center_size(canvas.center(), vec2(155., 55.));
        let ambiguous = links.ambiguous(key);
        let subtitle = if ambiguous {
            tr("Ambiguous")
        } else {
            match key {
                Target::Record(_) if links.uses.is_empty() => tr("Missing ID"),
                Target::Record(_) => tr("Entry ID"),
                Target::Module(_) => tr("Quoted module"),
                Target::Symbol(_) => tr("Symbol"),
            }
        };
        let mut jump = None;
        for (side, items) in [&links.sources, &links.uses].into_iter().enumerate() {
            let left = side == 0;
            let x = if left {
                canvas.left() + 109.
            } else {
                canvas.right() - 109.
            };
            let color = if left { BLUE } else { ACCENT };
            let start = view.pages[side] * PER_PAGE;
            let shown = &items[start..(start + PER_PAGE).min(items.len())];
            if shown.is_empty() {
                ui.painter().text(
                    pos2(x, canvas.center().y),
                    Align2::CENTER_CENTER,
                    if left {
                        tr("No indexed source")
                    } else {
                        tr("No indexed use")
                    },
                    FontId::proportional(12.),
                    MUTED,
                );
            }
            for (j, &link) in shown.iter().enumerate() {
                let y = canvas.center().y + (j as f32 - (shown.len() - 1) as f32 * 0.5) * 49.;
                let rect = Rect::from_center_size(pos2(x, y), vec2(202., 43.));
                if left {
                    edge(ui, rect.right_center(), center.left_center(), color);
                } else {
                    edge(ui, center.right_center(), rect.left_center(), color);
                }
                let (title, detail) = endpoint(&self.report, table, link, left);
                if node(ui, rect, &title, &detail, color, true) {
                    jump = Some(link);
                }
            }
        }
        if node(
            ui,
            center,
            &key.label(),
            subtitle,
            if ambiguous || (record && links.uses.is_empty()) {
                GOLD
            } else {
                ACCENT
            },
            links.symbol.is_some(),
        ) {
            jump = links.symbol.map(Link::Definition);
        }
        match jump? {
            Link::Entry(i) => Some(i),
            Link::Lua(i) => {
                let entry = self.report.lua.calls[i].entry;
                self.open_lua = entry.is_none();
                entry
            }
            Link::Definition(i) => {
                self.page = Page::Dependencies(i);
                self.filter = super::Filter::All;
                self.query.clear();
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::desktop::{
        App, Editor, Table,
        tests::{click, frame, label, shortcut},
    };
    use eframe::egui::{Context, Key, Modifiers, Shape};

    #[test]
    fn lua_list_opens_a_linked_graph_with_paged_clickable_entries() {
        let xml = r#"<CheatTable><CheatEntries>
<CheatEntry><ID>10</ID><Description>"A"</Description><VariableType>Byte</VariableType><Address>hero</Address></CheatEntry>
<CheatEntry><ID>11</ID><Description>"B"</Description><VariableType>Byte</VariableType><Address>hero</Address></CheatEntry>
<CheatEntry><ID>12</ID><Description>"C"</Description><VariableType>Byte</VariableType><Address>hero</Address></CheatEntry>
<CheatEntry><ID>13</ID><Description>"D"</Description><VariableType>Byte</VariableType><Address>hero</Address></CheatEntry>
<CheatEntry><ID>14</ID><Description>"E"</Description><VariableType>Byte</VariableType><Address>hero</Address></CheatEntry>
</CheatEntries><LuaScript>registerSymbol("hero", 1)
list.getMemoryRecordByID(12)</LuaScript></CheatTable>"#;
        let ctx = Context::default();
        crate::desktop::style(&ctx);
        let mut app = App {
            doc: Some(Editor::new(Table::parse(xml.into()).unwrap(), None)),
            ..Default::default()
        };
        frame(&ctx, &mut app, vec![]);
        shortcut(&ctx, &mut app, Key::I, Modifiers::COMMAND);
        click(&ctx, &mut app, "Lua");
        frame(&ctx, &mut app, vec![]);
        assert!(label(&frame(&ctx, &mut app, vec![]), "registerSymbol · L1").is_some());
        click(&ctx, &mut app, "#12");
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "#12  C").is_some());
        assert_eq!(
            out.shapes
                .iter()
                .filter(|s| matches!(s.shape, Shape::CubicBezier(_)))
                .count(),
            2
        );
        click(&ctx, &mut app, "Next");
        frame(&ctx, &mut app, vec![]);
        assert!(label(&frame(&ctx, &mut app, vec![]), "Uses · 5").is_some());
        click(&ctx, &mut app, "›");
        click(&ctx, &mut app, "#14  E");
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.selected, Some(4));
        assert!(doc.report.is_none());
        shortcut(&ctx, &mut app, Key::I, Modifiers::COMMAND);
        click(&ctx, &mut app, "Graph");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "registerSymbol · L1");
        let doc = app.doc.unwrap();
        assert!(doc.show_lua && doc.report.is_none() && !doc.watches.connected());
        assert_eq!(doc.table.to_xml().unwrap(), xml);
    }
}
