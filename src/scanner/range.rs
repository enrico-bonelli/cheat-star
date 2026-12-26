//! A separate bounded search. Results never enter the live address table
//! implicitly, including while switching between a file and an attached game.
use super::*;
use cheat_star::scan::{GROUP, Matches, MemoryImage, Request};

struct Worker {
    progress: Arc<Progress>,
    task: JoinHandle<Result<Matches>>,
}
impl Drop for RangeSearch {
    fn drop(&mut self) {
        if let Some(worker) = &self.worker {
            worker.progress.cancel();
        }
    }
}
pub(super) struct RangeSearch {
    image: Option<(String, Arc<MemoryImage>)>,
    regions: Vec<cheat_star::scan::Region>,
    loading: crate::desktop::sampling::Pending<Vec<cheat_star::scan::Region>>,
    list_requested: bool,
    modules: Vec<cheat_star::scan::Module>,
    loading_modules: crate::desktop::sampling::Pending<Vec<cheat_star::scan::Module>>,
    modules_requested: bool,
    choice: Option<(Vec<cheat_star::Address>, bool)>,
    start: String,
    end: String,
    request: Request,
    matches: Option<Arc<Matches>>,
    worker: Option<Worker>,
    error: Option<String>,
}
impl Default for RangeSearch {
    fn default() -> Self {
        Self {
            image: None,
            regions: Vec::new(),
            loading: Default::default(),
            list_requested: false,
            modules: Vec::new(),
            loading_modules: Default::default(),
            modules_requested: false,
            choice: None,
            start: String::new(),
            end: String::new(),
            request: Request {
                vartype: 8,
                option: 1,
                case_sensitive: true,
                ..Default::default()
            },
            matches: None,
            worker: None,
            error: None,
        }
    }
}
impl RangeSearch {
    fn run(&mut self, live: Option<Arc<Session>>, refine: bool) -> Result<()> {
        let image = self.image.as_ref().map(|(_, i)| i.clone());
        anyhow::ensure!(image.is_some() || live.is_some(), tr("Select a game first"));
        let hex = |text: &str| {
            let raw = text.trim();
            u64::from_str_radix(
                raw.strip_prefix("0x")
                    .or_else(|| raw.strip_prefix("0X"))
                    .unwrap_or(raw),
                16,
            )
            .context(tr("Expected hexadecimal address"))
        };
        let mut query = self.request.clone();
        query.range = hex(&self.start)?..hex(&self.end)?;
        anyhow::ensure!(!query.range.is_empty(), tr("End must exceed start."));
        let previous = if refine {
            Some(self.matches.clone().context(tr("Run a first scan"))?)
        } else {
            None
        };
        let progress = Arc::new(Progress::default());
        let control = progress.clone();
        let task = thread::Builder::new()
            .name("range-search".into())
            .spawn(move || {
                if let Some(image) = image {
                    image.query(query, previous.as_deref(), &control)
                } else {
                    live.unwrap().query(query, previous.as_deref(), &control)
                }
            })?;
        self.worker = Some(Worker { task, progress });
        self.error = None;
        Ok(())
    }
    fn poll(&mut self) {
        if self
            .worker
            .as_ref()
            .is_some_and(|job| job.task.is_finished())
        {
            let job = self.worker.take().unwrap();
            let result = job.task.join();
            if job.progress.cancelled() {
                self.error = Some(tr("Scan cancelled. Previous results kept.").into());
                return;
            }
            match result {
                Ok(Ok(matches)) => self.matches = Some(Arc::new(matches)),
                Ok(Err(err)) => self.error = Some(crate::desktop::i18n::engine(&err)),
                Err(_) => self.error = Some(tr("Scan worker stopped unexpectedly").into()),
            }
        }
    }
    fn load_image(&mut self, name: String, image: MemoryImage) {
        self.loading.invalidate();
        self.loading_modules.invalidate();
        self.list_requested = false;
        self.modules_requested = false;
        self.regions.clear();
        self.modules = image.modules().into_iter().filter(|m| m.size > 0).collect();
        self.image = Some((name, Arc::new(image)));
        self.matches = None;
        self.error = None;
        self.start = "1".into();
        self.end = "8000000000000000".into();
    }

    fn form(&mut self, ui: &mut Ui, live: Option<&Arc<Session>>) {
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr("Open image…")).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .pick_file()
            {
                match MemoryImage::open(&path) {
                    Ok(m) => {
                        self.load_image(crate::desktop::filename(&path), m);
                    }
                    Err(e) => self.error = Some(crate::desktop::i18n::engine(&e)),
                }
            }
            if let Some((name, _)) = &self.image {
                ui.colored_label(
                    ACCENT,
                    localized_format!("Simulated · {name}", "Simulazione · {name}"),
                );
                if ui.button(tr("Unload")).clicked() {
                    *self = Default::default();
                }
            } else if let Some(s) = live {
                ui.label(format!("{} · PID {}", tr("Read only"), s.process().pid));
            } else {
                ui.label(tr("Use an image or connect a process."));
            }
        });
        ui.horizontal(|ui| {
            for (title, v) in [
                ("Start (hex)", &mut self.start),
                ("End (exclusive)", &mut self.end),
            ] {
                ui.label(tr(title));
                ui.add(TextEdit::singleline(v).desired_width(145.));
            }
        });
        let live = live.filter(|_| self.image.is_none());
        if live.is_some() || !self.modules.is_empty() {
            ui.horizontal(|ui| {
                if let Some(s) = live {
                    if ui.button(tr("Modules")).clicked() {
                        self.modules_requested = true;
                    }
                    if self.modules_requested
                        && let Some(result) = self.loading_modules.poll(ui.ctx(), || {
                            let session = s.clone();
                            move || session.modules()
                        })
                    {
                        self.modules_requested = false;
                        match result {
                            Ok(rows) => self.modules = rows,
                            Err(err) => self.error = Some(crate::desktop::i18n::engine(&err)),
                        }
                    }
                }
                if !self.modules.is_empty() {
                    egui::ComboBox::from_id_salt("modules")
                        .width(275.)
                        .selected_text(tr("Select module"))
                        .show_ui(ui, |ui| {
                            ScrollArea::vertical().max_height(190.).show_rows(
                                ui,
                                20.,
                                self.modules.len(),
                                |ui, range| {
                                    for module in &self.modules[range] {
                                        let end = module.base.saturating_add(module.size);
                                        let label = format!(
                                            "{} {:X}–{:X} {}",
                                            module.format.label(),
                                            module.base,
                                            end,
                                            module.name
                                        );
                                        if ui
                                            .add(egui::Button::new(&label).truncate())
                                            .on_hover_text(&label)
                                            .clicked()
                                        {
                                            self.start = format!("{:X}", module.base);
                                            self.end = format!("{end:X}");
                                            ui.close();
                                        }
                                    }
                                },
                            );
                        });
                }
            });
        }
        if let Some(s) = live {
            ui.horizontal(|ui| {
                if ui.button(tr("Regions")).clicked() {
                    self.list_requested = true;
                }
                if self.list_requested
                    && let Some(result) = self.loading.poll(ui.ctx(), || {
                        let session = s.clone();
                        move || session.readable_regions()
                    })
                {
                    self.list_requested = false;
                    match result {
                        Ok(rows) => self.regions = rows,
                        Err(err) => self.error = Some(crate::desktop::i18n::engine(&err)),
                    }
                }
                if !self.regions.is_empty() {
                    egui::ComboBox::from_id_salt("mappings")
                        .width(275.)
                        .selected_text(tr("Select region"))
                        .show_ui(ui, |ui| {
                            ScrollArea::vertical().max_height(190.).show_rows(
                                ui,
                                20.,
                                self.regions.len(),
                                |ui, range| {
                                    for region in &self.regions[range] {
                                        let label = format!(
                                            "{} {:X}–{:X} {}",
                                            region.permissions,
                                            region.span.start,
                                            region.span.end,
                                            region.name
                                        );
                                        if ui
                                            .add(egui::Button::new(&label).truncate())
                                            .on_hover_text(&label)
                                            .clicked()
                                        {
                                            self.start = format!("{:X}", region.span.start);
                                            self.end = format!("{:X}", region.span.end);
                                            ui.close();
                                        }
                                    }
                                },
                            );
                        });
                }
            });
        }
        let q = &mut self.request;
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Protection"));
            egui::ComboBox::from_id_salt("range-protection")
                .width(120.)
                .selected_text(match q.flags.as_str() {
                    "" => tr("Any"),
                    "+X" => tr("+X (code)"),
                    "+X-W" => tr("+X-W (code)"),
                    "+W" => tr("+W (writable)"),
                    _ => tr("Custom"),
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut q.flags, String::new(), tr("Any"));
                    ui.selectable_value(&mut q.flags, "+X".into(), tr("+X (code)"));
                    ui.selectable_value(&mut q.flags, "+X-W".into(), tr("+X-W (code)"));
                    ui.selectable_value(&mut q.flags, "+W".into(), tr("+W (writable)"));
                });
            ui.add(
                TextEdit::singleline(&mut q.flags)
                    .desired_width(85.)
                    .hint_text("+X-W*C"),
            );
            if matches!(q.vartype, 6 | 7) {
                ui.checkbox(&mut q.case_sensitive, tr("Case sensitive"));
            }
        });
        ui.horizontal_wrapped(|ui| {
            let was_type = q.vartype;
            let types = [
                "U8", "U16", "U32", "U64", "Float", "Double", "UTF-8", "UTF-16LE", "AOB", "Bits",
            ];
            egui::ComboBox::from_id_salt("range-type")
                .selected_text(if q.vartype == GROUP {
                    tr("Group")
                } else {
                    types.get(q.vartype as usize).copied().unwrap_or("—")
                })
                .show_ui(ui, |ui| {
                    for (n, title) in types.iter().enumerate() {
                        ui.selectable_value(&mut q.vartype, n as u8, tr(title));
                    }
                    ui.selectable_value(&mut q.vartype, GROUP, tr("Group"));
                });
            if was_type != q.vartype {
                q.option = 1;
            }
            let options = [
                "Unknown",
                "Exact",
                "Between",
                ">",
                "<",
                "Increased",
                "+ Δ",
                "Decreased",
                "− Δ",
                "Changed",
                "Unchanged",
            ];
            egui::ComboBox::from_id_salt("range-option")
                .selected_text(tr(options.get(q.option as usize).copied().unwrap_or("—")))
                .show_ui(ui, |ui| {
                    for (n, title) in options.iter().enumerate() {
                        if q.vartype <= 5
                            || n == 1
                            || q.vartype != GROUP && matches!(n, 9 | 10)
                            || q.vartype == 9 && matches!(n, 5 | 7)
                        {
                            ui.selectable_value(&mut q.option, n as u8, tr(title));
                        }
                    }
                });
            if matches!(q.vartype, 4 | 5) && q.option == 1 {
                let modes = ["Rounded", "Extreme", "Truncated"];
                egui::ComboBox::from_id_salt("range-rounding")
                    .selected_text(tr(modes.get(q.rounding as usize).copied().unwrap_or("—")))
                    .show_ui(ui, |ui| {
                        for (n, title) in modes.iter().enumerate() {
                            ui.selectable_value(&mut q.rounding, n as u8, tr(title));
                        }
                    });
            }
        });
        if matches!(q.option, 1..=4 | 6 | 8) {
            ui.horizontal(|ui| {
                ui.label(tr("Value"));
                let input = ui.add(
                    TextEdit::singleline(&mut q.low)
                        .desired_width(if q.vartype == GROUP { 400. } else { 205. })
                        .hint_text(match q.vartype {
                            8 => "A? 71 ?? C4",
                            GROUP => "4:100 F:1.5 W:8 2R:1-50",
                            _ => "",
                        }),
                );
                if q.vartype == GROUP {
                    input.on_hover_text(tr("Values that lie next to each other in memory, as type:value.\n1 2 4 8 = integers · F D = floats · S SU = text · W = skip bytes\nR = range (4R:1-50) · P = add only these to the table (4P:100)\nBA:4 = alignment · BS:64 = block size · OOO: = any order"));
                }
                if q.option == 2 {
                    ui.add(TextEdit::singleline(&mut q.high).desired_width(135.));
                }
            });
        }
        let first = q.option <= 4 && (self.image.is_some() || live.is_some());
        let mut run = None;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(first, Button::new(tr("First scan")))
                .clicked()
            {
                run = Some(false)
            }
            if ui
                .add_enabled(
                    self.matches.is_some() && q.option != 0,
                    Button::new(tr("Next scan")),
                )
                .clicked()
            {
                run = Some(true)
            }
        });
        if let Some(refine) = run
            && let Err(e) = self.run(live.cloned(), refine)
        {
            self.error = Some(crate::desktop::i18n::engine(&e));
        }
    }
    fn draw(&mut self, ctx: &egui::Context, live: Option<&Arc<Session>>) -> bool {
        self.poll();
        let mut close = false;
        let modal = egui::Modal::new("range-search".into()).show(ctx, |ui| {
            ui.set_width(515.);
            ui.horizontal(|ui| {
                ui.heading(tr("Range scan"));
                close = ui.button(tr("Close")).clicked();
            });
            if let Some(job) = &self.worker {
                ctx.request_repaint_after(Duration::from_millis(40));
                ui.horizontal(|ui| {
                    ui.add(
                        egui::ProgressBar::new(job.progress.fraction())
                            .desired_width(360.)
                            .show_percentage(),
                    );
                    if ui.button(tr("Cancel")).clicked() {
                        job.progress.cancel();
                    }
                });
            } else {
                self.form(ui, live);
            }
            if let Some(reason) = &self.error {
                ui.colored_label(Color32::LIGHT_RED, reason);
            }
            if let Some(hits) = &self.matches {
                let n = hits.rows.len();
                ui.label(localized_format!(
                    "{n} matches · at scan",
                    "{n} risultati · alla scansione"
                ));
                ScrollArea::both()
                    .max_height(155.)
                    .show_rows(ui, 20., n, |ui, range| {
                        for index in range {
                            let row = &hits.rows[index];
                            let bit = row.bit.map(|n| format!(".{n}")).unwrap_or_default();
                            let label = format!(
                                "{:X}{bit}   {}",
                                row.address,
                                row.value
                                    .chars()
                                    .take(100)
                                    .map(|c| if c.is_control() { '�' } else { c })
                                    .collect::<String>()
                            );
                            ui.horizontal(|ui| {
                                if let Some(address) = hits.live_address(index) {
                                    if ui.small_button(tr("Browse memory")).clicked() {
                                        self.choice = Some((vec![address], false));
                                        close = true;
                                    }
                                    if ui
                                        .small_button(tr("Add to table"))
                                        .on_hover_text(tr(address.kind.name()))
                                        .clicked()
                                    {
                                        self.choice = Some((hits.live_addresses(index), true));
                                        close = true;
                                    }
                                }
                                if ui
                                    .button(egui::RichText::new(label).monospace())
                                    .on_hover_text(tr("Copy address"))
                                    .clicked()
                                {
                                    ui.ctx().copy_text(format!("{:X}{bit}", row.address));
                                }
                            });
                        }
                    });
            }
        });
        close || modal.should_close()
    }
}
impl Scanner {
    pub(crate) fn range_dialog(&mut self, ctx: &egui::Context) -> Vec<Record> {
        let Some(dialog) = self.range.as_mut() else {
            return Vec::new();
        };
        if dialog.draw(ctx, self.session.as_ref()) {
            let choice = dialog.choice.take();
            self.range = None;
            if let Some((addresses, add)) = choice {
                if add {
                    return addresses
                        .into_iter()
                        .map(|address| Record::direct(String::new(), address))
                        .collect();
                }
                if let Some(address) = addresses.first() {
                    self.viewer.browse(address.location, address.kind);
                }
            }
        }
        Vec::new()
    }
    pub(crate) fn range_open(&self) -> bool {
        self.range.is_some()
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_adds_its_picked_values_to_the_table() {
        // Waits until the new program has replaced the copy of this one.
        let child = cheat_star::scan::Launched::command("sleep", &["30".into()]).unwrap();
        let session = child.attach().unwrap();
        let session = Arc::new(session);
        let mut dialog = RangeSearch::default();
        // The auxiliary vector starts a few words above the stack pointer.
        // AT_PAGESZ (6) and its value 4096 are next to each other in it.
        dialog.request.vartype = GROUP;
        dialog.request.low = "8:6 8P:4096 BA:8".into();
        // The kernel names the new program shortly before it places and fills
        // its stack, so the first attempts can come too early.
        let started = std::time::Instant::now();
        let found = |d: &RangeSearch| d.matches.as_ref().is_some_and(|m| !m.rows.is_empty());
        while !found(&dialog) {
            assert!(started.elapsed().as_secs() < 5, "{:?}", dialog.error);
            let regions = session.readable_regions().unwrap();
            let Some(stack) = regions.iter().find(|r| r.name == "[stack]") else {
                continue;
            };
            dialog.start = format!("{:X}", stack.span.start);
            dialog.end = format!("{:X}", stack.span.end);
            dialog.run(Some(session.clone()), false).unwrap();
            while dialog.worker.is_some() {
                dialog.poll();
                thread::yield_now();
            }
        }
        let hits = dialog.matches.as_ref().unwrap();
        assert_eq!(hits.rows[0].value, "4096");
        let [address] = hits.live_addresses(0)[..] else {
            panic!("expected one picked value");
        };
        assert_eq!(address.location, hits.rows[0].address + 8);
        assert_eq!((address.kind, address.bytes), (Kind::U64, 8));
    }

    #[test]
    fn simulated_range_keeps_last_matches_after_invalid_refinement() {
        let mut dialog = RangeSearch::default();
        let m = MemoryImage::parse(include_bytes!("../../tests/fixtures/bytes.json")).unwrap();
        dialog.load_image("demo".into(), m);
        assert_eq!(dialog.modules.len(), 1);
        assert_eq!(
            (dialog.modules[0].base, dialog.modules[0].size),
            (0x1000, 8)
        );
        dialog.start = "1000".into();
        dialog.end = "1004".into();
        dialog.request.low = "A? 71 ?? C4".into();
        dialog.run(None, false).unwrap();
        while dialog.worker.is_some() {
            dialog.poll();
            thread::yield_now();
        }
        let original = dialog.matches.as_ref().unwrap().clone();
        assert_eq!(original.rows[0].address, 0x1000);
        dialog.request.low = "GG".into();
        dialog.run(None, true).unwrap();
        while dialog.worker.is_some() {
            dialog.poll();
            thread::yield_now();
        }
        assert!(dialog.error.is_some() && Arc::ptr_eq(&original, dialog.matches.as_ref().unwrap()));
    }
}
