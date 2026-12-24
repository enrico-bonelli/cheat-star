//! Static compatibility report, built on demand for the current table revision.
mod graph;
use crate::desktop::i18n::tr;
use crate::desktop::{ACCENT, Editor, MUTED, watch::Watches};
use cheat_star::{
    Table,
    compat::{Origin, Report, Status},
};
use eframe::egui::{self, Color32, Context, RichText, ScrollArea, Ui};

#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
enum Filter {
    All,
    Status(Status),
    Live,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Page {
    Entries,
    Symbols,
    Scripts,
    Lua,
    Graph,
    Dependencies(usize),
}

pub struct Dialog {
    report: Report,
    query: String,
    page: Page,
    graph: graph::View,
    open_lua: bool,
    // Script entry and optional symbol index. Include scripts without exports.
    declarations: Vec<(usize, Option<usize>)>,
    filter: Filter,
}

fn row_count(n: usize) -> String {
    if n == 1 {
        tr("1 row").into()
    } else {
        localized_format!("{n} rows", "{n} voci")
    }
}

impl Dialog {
    pub fn new(table: &Table) -> Self {
        let mut report = table.compatibility();
        if crate::desktop::i18n::italian() {
            for row in &mut report.rows {
                row.detail = crate::desktop::i18n::diagnostic(&row.detail);
            }
            for symbol in &mut report.symbols {
                if let Some(issue) = &mut symbol.issue {
                    *issue = crate::desktop::i18n::diagnostic(issue);
                }
            }
        }
        let mut declarations = Vec::new();
        for (i, symbol) in report.symbols.iter().enumerate() {
            declarations.extend(symbol.providers.iter().map(|&entry| (entry, Some(i))));
        }
        for (&entry, script) in &report.scripts {
            if script.exports.is_empty() {
                declarations.push((entry, None));
            }
        }
        declarations.sort_unstable();
        Self {
            report,
            query: String::new(),
            page: Page::Entries,
            graph: graph::View::default(),
            open_lua: false,
            declarations,
            filter: Filter::All,
        }
    }

    fn header(&mut self, ui: &mut Ui) -> bool {
        let mut close = false;
        ui.horizontal(|ui| {
            ui.heading(tr("CT compatibility"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = ui.button(tr("Close")).clicked();
            });
        });
        ui.horizontal_wrapped(|ui| {
            for (page, label) in [
                (Page::Entries, tr("Entries").to_owned()),
                (
                    Page::Symbols,
                    localized_format!("Symbols ({})", "Simboli ({})", self.report.symbols.len()),
                ),
                (
                    Page::Scripts,
                    format!("Auto Assembler ({})", self.report.scripts.len()),
                ),
                (Page::Lua, "Lua".to_owned()),
                (Page::Graph, tr("Graph").to_owned()),
            ] {
                if page == Page::Lua
                    && !self.report.has_lua
                    && !self.report.scripts.values().any(|s| s.lua)
                {
                    continue;
                }
                if page == Page::Scripts && self.report.scripts.is_empty() {
                    continue;
                }
                if ui.selectable_label(self.page == page, label).clicked() {
                    self.page = page;
                    self.query.clear();
                    self.filter = Filter::All;
                }
            }
        });
        if matches!(self.page, Page::Entries | Page::Symbols) {
            ui.horizontal_wrapped(|ui| {
                let external = self.report.count(Status::External);
                let supported = self.report.count(Status::Standalone) + external;
                let summary = localized_format!(
                    "{supported} supported expressions · {external} need a symbol or module",
                    "{supported} espressioni supportate · {external} richiedono un simbolo o un modulo"
                );
                ui.colored_label(MUTED,summary);
                if self.report.has_lua {
                    ui.colored_label(MUTED, tr("Table Lua inactive"));
                }
            });
        }
        ui.separator();
        close
    }

    fn symbol_list(&mut self, ui: &mut Ui, watches: &Watches) {
        let query = self.query.trim().to_ascii_lowercase();
        let indices: Vec<_> = self
            .report
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                s.name.contains(&query)
                    || s.definition
                        .as_ref()
                        .is_some_and(|d| d.to_ascii_lowercase().contains(&query))
            })
            .map(|(i, _)| i)
            .collect();
        if indices.is_empty() {
            ui.weak(tr("No matching symbols."));
            return;
        }
        ui.small(tr(
            "Select a symbol to inspect its dependencies and session binding.",
        ));
        ScrollArea::vertical()
            .id_salt(("symbols", &query))
            .auto_shrink([false, false])
            .max_height(224.)
            .show_rows(ui, 26., indices.len(), |ui, range| {
                for &i in &indices[range] {
                    let s = &self.report.symbols[i];
                    let info = match s.origin {
                        Origin::Table => s.issue.clone().unwrap_or_else(|| {
                            localized_format!(
                                "Table · {}",
                                "Tabella · {}",
                                s.definition.as_deref().unwrap_or("")
                            )
                        }),
                        Origin::Module => tr("Quoted module").into(),
                        Origin::External => {
                            if watches.bound(&s.name) {
                                tr("Session binding").into()
                            } else if s.providers.len() == 1 {
                                "AA · 1 script".into()
                            } else if !s.providers.is_empty() {
                                localized_format!(
                                    "AA · {} scripts",
                                    "AA · {} script",
                                    s.providers.len()
                                )
                            } else {
                                tr("Symbol or module").into()
                            }
                        }
                    };
                    ui.horizontal(|ui| {
                        let name = if s.name.is_empty() {
                            tr("(unnamed)")
                        } else {
                            &s.name
                        };
                        if ui
                            .add_sized([220., 26.], egui::Button::new(name).truncate())
                            .on_hover_text(name)
                            .clicked()
                        {
                            self.page = Page::Dependencies(i);
                            self.filter = Filter::All;
                            self.query.clear();
                        }
                        ui.monospace(row_count(s.entries.len()));
                        let color = if s.issue.is_some() {
                            Color32::LIGHT_RED
                        } else {
                            MUTED
                        };
                        ui.add(egui::Label::new(RichText::new(&info).color(color)).truncate())
                            .on_hover_text(info);
                    });
                }
            });
    }

    fn scripts(&mut self, ui: &mut Ui, table: &Table) -> Option<usize> {
        let linked = self.report.script_dependents();
        ui.small(localized_format!(
            "Possible dependencies · {linked}   |   Select a script to preview it or a symbol to see its uses.",
            "Possibili dipendenze · {linked}   |   Scegli uno script per l’anteprima o un simbolo per le dipendenze."
        ));
        let query = self.query.trim().to_lowercase();
        // A single script can contribute thousands of symbols. Search its
        // entry text once, even when none of the names match.
        let mut visible = Vec::new();
        for group in self.declarations.chunk_by(|a, b| a.0 == b.0) {
            let matches = query.is_empty() || table.entries[group[0].0].matches(&query);
            visible.extend(group.iter().copied().filter(|&(_, symbol)| {
                matches || symbol.is_some_and(|i| self.report.symbols[i].name.contains(&query))
            }));
        }
        if visible.is_empty() {
            ui.weak(tr("No matching entries."));
        }
        let mut go = None;
        ScrollArea::vertical()
            .id_salt(("aa", &query))
            .auto_shrink([false, false])
            .max_height(224.)
            .show_rows(ui, 26., visible.len(), |ui, range| {
                for &(entry, index) in &visible[range] {
                    let script = &self.report.scripts[&entry];
                    let e = &table.entries[entry];
                    let title = format!("#{}  {}", e.id, e.description.value);
                    let mut tags = Vec::new();
                    if script.enable {
                        tags.push("[ENABLE]");
                    }
                    if script.disable {
                        tags.push("[DISABLE]");
                    }
                    if script.lua {
                        tags.push("Lua");
                    }
                    if script.partial {
                        tags.push(tr("Partial index"));
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .add_sized([210., 26.], egui::Button::new(&title).truncate())
                            .on_hover_text(format!("{title}\n{}", tags.join(" · ")))
                            .clicked()
                        {
                            go = Some(entry);
                        }
                        if let Some(i) = index {
                            let symbol = &self.report.symbols[i];
                            let reg = &script.exports[&symbol.name];
                            if ui
                                .add_sized([156., 26.], egui::Button::new(&symbol.name).truncate())
                                .on_hover_text(&symbol.name)
                                .clicked()
                            {
                                self.page = Page::Dependencies(i);
                                self.filter = Filter::All;
                                self.query.clear();
                            }
                            ui.monospace(format!("L{}", reg.line));
                            if symbol.origin == Origin::Table {
                                ui.colored_label(Color32::LIGHT_YELLOW, tr("Table definition"));
                            } else {
                                let n = symbol.entries.len();
                                ui.colored_label(if n > 0 { ACCENT } else { MUTED }, row_count(n));
                                if symbol.providers.len() > 1 {
                                    ui.colored_label(Color32::LIGHT_YELLOW, tr("Ambiguous"));
                                }
                            }
                        } else {
                            ui.weak(tr("No literal declarations"));
                        }
                        if script.lua {
                            ui.small("Lua");
                        }
                        if script.partial {
                            ui.colored_label(Color32::LIGHT_YELLOW, "!")
                                .on_hover_text(tr("Partial index"));
                        }
                    });
                }
            });
        go
    }

    fn entries(
        &mut self,
        ui: &mut Ui,
        table: &Table,
        watches: &mut Watches,
        live: &crate::desktop::Live,
    ) -> Option<usize> {
        // Use existing samples only. Opening a report never starts a watch.
        let sampled = |i: usize, watches: &Watches| {
            if watches.contains(i) {
                watches.reading(i).is_some()
            } else {
                live.resource(&table.entries[i]).is_some()
            }
        };
        let selected = match self.page {
            Page::Dependencies(i) => Some(&self.report.symbols[i]),
            _ => None,
        };
        let mut go = None;
        if let Some(symbol) = selected {
            ui.horizontal(|ui| {
                if ui.button(tr("View graph")).clicked() {
                    let key = if symbol.origin == Origin::Module {
                        cheat_star::compat::Target::Module(symbol.name.clone())
                    } else {
                        cheat_star::compat::Target::Symbol(symbol.name.clone())
                    };
                    self.graph.select(&key);
                    self.page = Page::Graph;
                    self.query.clear();
                }
                ui.strong(if symbol.entries.len() == 1 {
                    tr("1 dependent row").into()
                } else {
                    localized_format!(
                        "{} dependent rows",
                        "{} voci dipendenti",
                        symbol.entries.len()
                    )
                });
                ui.add(egui::Label::new(&symbol.name).truncate())
                    .on_hover_text(&symbol.name);
            });
            if !symbol.providers.is_empty() {
                let hint = if symbol.origin == Origin::Table {
                    tr("The table definition takes priority over these script declarations.")
                } else if symbol.providers.len() > 1 {
                    tr("Multiple scripts declare this name. None is selected automatically.")
                } else {
                    tr("Possible source · Scripts remain inactive.")
                };
                ui.small(hint);
                ScrollArea::vertical()
                    .id_salt(("providers", self.page))
                    .max_height(62.)
                    .show_rows(ui, 26., symbol.providers.len(), |ui, range| {
                        for &i in &symbol.providers[range] {
                            let e = &table.entries[i];
                            let reg = &self.report.scripts[&i].exports[&symbol.name];
                            let name = format!("#{}  {}", e.id, e.description.value);
                            ui.horizontal(|ui| {
                                if ui
                                    .add_sized([250., 26.], egui::Button::new(&name).truncate())
                                    .on_hover_text(name)
                                    .clicked()
                                {
                                    go = Some(i);
                                }
                                ui.monospace(format!("L{}", reg.line));
                                if let Some(line) = reg.unregister_line {
                                    ui.weak(format!("unregistersymbol · L{line}"));
                                }
                            });
                        }
                    });
            }
            if let Some(issue) = &symbol.issue {
                ui.colored_label(Color32::LIGHT_RED, issue);
            } else if let Some(def) = &symbol.definition {
                ui.add(egui::Label::new(RichText::new(def).monospace()).truncate())
                    .on_hover_text(def);
            } else if symbol.origin == Origin::External {
                if symbol.entries.is_empty() {
                    return go;
                }
                if watches.connected() {
                    watches.symbol_editor(ui, &symbol.name);
                } else {
                    ui.weak(tr("Use for table in Scanner enables session bindings."));
                }
            } else {
                ui.weak(tr("Quoted filenames require a unique mapped module."));
            }
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(
                    &mut self.filter,
                    Filter::All,
                    localized_format!("All {}", "Tutte {}", self.report.rows.len()),
                );
                for status in Status::ALL {
                    let title = format!("{} {}", tr(status.label()), self.report.count(status));
                    ui.selectable_value(&mut self.filter, Filter::Status(status), title);
                }
                let count = (0..table.entries.len())
                    .filter(|&i| sampled(i, watches))
                    .count();
                if count > 0 || self.filter == Filter::Live {
                    ui.selectable_value(
                        &mut self.filter,
                        Filter::Live,
                        localized_format!("Live {count}", "Attive {count}"),
                    )
                    .on_hover_text(tr(
                        "Rows with a current value from an active watch or game monitor",
                    ));
                }
            });
        }
        let query = self.query.trim().to_lowercase();
        let indices: Vec<_> = self
            .report
            .rows
            .iter()
            .enumerate()
            .filter(|(i, row)| {
                (match self.filter {
                    Filter::All => true,
                    Filter::Status(s) => s == row.status,
                    Filter::Live => sampled(*i, watches),
                }) && selected.is_none_or(|s| s.entries.binary_search(i).is_ok())
                    && (query.is_empty()
                        || table.entries[*i].matches(&query)
                        || row.detail.to_lowercase().contains(&query))
            })
            .map(|(i, _)| i)
            .collect();
        if indices.is_empty() {
            ui.weak(tr("No matching entries."));
            return go;
        }
        ui.small(tr("Select an entry to open it in the inspector."));
        ScrollArea::vertical()
            .id_salt(("report-rows", self.filter, self.page, &query))
            .auto_shrink([false, false])
            .max_height(if selected.is_some_and(|s| !s.providers.is_empty()) {
                108.
            } else if selected.is_some() {
                150.
            } else {
                202.
            })
            .show_rows(ui, 26., indices.len(), |ui, range| {
                for &i in &indices[range] {
                    let row = &self.report.rows[i];
                    let e = &table.entries[i];
                    let name = format!("#{}  {}", e.id, e.description.value);
                    let color = match row.status {
                        Status::Unsupported => Color32::LIGHT_RED,
                        Status::External => Color32::LIGHT_YELLOW,
                        Status::Standalone => ACCENT,
                        _ => MUTED,
                    };
                    ui.horizontal(|ui| {
                        if ui
                            .add_sized([215., 26.], egui::Button::new(&name).truncate())
                            .on_hover_text(format!("{name}\n{}", e.address.value))
                            .clicked()
                        {
                            go = Some(i);
                        }
                        ui.add_sized(
                            [94., 24.],
                            egui::Label::new(RichText::new(tr(row.status.label())).color(color)),
                        );
                        if sampled(i, watches) {
                            ui.colored_label(ACCENT, tr("Live"));
                        }
                        ui.add(egui::Label::new(&row.detail).truncate())
                            .on_hover_text(&row.detail);
                    });
                }
            });
        go
    }
}

impl Editor {
    pub fn draw_report(&mut self, ctx: &Context, live: &crate::desktop::Live) {
        let Some(mut dialog) = self.report.take() else {
            return;
        };
        let mut close = false;
        let mut go = None;
        let response = egui::Modal::new("compatibility-report".into()).show(ctx, |ui| {
            ui.set_width(658.);
            close = dialog.header(ui);
            let hint = match dialog.page {
                Page::Symbols => tr("Find a symbol or definition"),
                Page::Scripts => tr("Find a script or declared symbol"),
                Page::Lua => tr("Find a script, call or target"),
                Page::Graph => tr("Find a symbol, module or #ID"),
                _ => tr("Find an entry, address or diagnostic"),
            };
            ui.add(
                egui::TextEdit::singleline(&mut dialog.query)
                    .desired_width(f32::INFINITY)
                    .hint_text(hint),
            );
            match dialog.page {
                Page::Symbols => dialog.symbol_list(ui, &self.watches),
                Page::Scripts => go = dialog.scripts(ui, &self.table),
                Page::Lua => go = dialog.lua_list(ui, &self.table),
                Page::Graph => go = dialog.graph_panel(ui, &self.table),
                _ => go = dialog.entries(ui, &self.table, &mut self.watches, live),
            }
        });
        if dialog.open_lua {
            self.show_lua = true;
            ctx.request_repaint();
        } else if let Some(i) = go {
            self.organization.reset_selection();
            self.selected = Some(i);
            self.reveal_selection();
            ctx.request_repaint();
        } else if !close && !response.should_close() {
            self.report = Some(dialog);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::desktop::{
        App, Editor, Table,
        tests::{click, frame, label, shortcut},
    };
    use eframe::egui::{Context, Key, Modifiers};

    #[test]
    fn aa_report_navigates_both_ends_without_changing_the_table() {
        let xml = r#"<CheatTable><CheatEntries>
<CheatEntry><ID>10</ID><Description>"Source one"</Description>
<AssemblerScript>[ENABLE]
registersymbol(player)
[DISABLE]
unregistersymbol(player)</AssemblerScript></CheatEntry>
<CheatEntry><ID>11</ID><Description>"Source two"</Description>
<AssemblerScript>registersymbol(PLAYER)</AssemblerScript></CheatEntry>
<CheatEntry><ID>20</ID><GroupHeader>1</GroupHeader><CheatEntries>
<CheatEntry><ID>21</ID><Description>"Energy"</Description>
<VariableType>4 Bytes</VariableType><Address>[Player]+20</Address></CheatEntry>
</CheatEntries></CheatEntry></CheatEntries></CheatTable>"#;
        let ctx = Context::default();
        crate::desktop::style(&ctx);
        let mut app = App {
            doc: Some(Editor::new(Table::parse(xml.into()).unwrap(), None)),
            ..Default::default()
        };
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Collapse all");
        shortcut(&ctx, &mut app, Key::I, Modifiers::COMMAND);
        click(&ctx, &mut app, "Auto Assembler (2)");
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        for text in ["#10  Source one", "#11  Source two", "Ambiguous", "L2"] {
            assert!(label(&out, text).is_some(), "missing {text}");
        }
        click(&ctx, &mut app, "player");
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        for text in [
            "#10  Source one",
            "#11  Source two",
            "unregistersymbol · L4",
            "#21  Energy",
        ] {
            assert!(label(&out, text).is_some(), "missing {text}");
        }
        click(&ctx, &mut app, "#21  Energy");
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.selected, Some(3));
        assert!(!doc.collapsed[2]);
        shortcut(&ctx, &mut app, Key::I, Modifiers::COMMAND);
        click(&ctx, &mut app, "Symbols (1)");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "player");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "#11  Source two");
        let doc = app.doc.unwrap();
        assert_eq!(doc.selected, Some(1));
        assert!(doc.report.is_none() && !doc.watches.connected());
        assert_eq!(doc.table.to_xml().unwrap(), xml);
    }
}
