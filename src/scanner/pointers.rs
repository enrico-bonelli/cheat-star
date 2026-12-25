//! Interactive pointer scanner modal with non-zero offsets and cross-restart rescanning.
use super::*;
use cheat_star::scan::{PointerPath, PointerScanOptions};

enum Outcome {
    Scan {
        pid: u32,
        paths: Vec<PointerPath>,
        truncated_edges: bool,
        truncated_results: bool,
        truncated_search: bool,
    },
    Rescan {
        pid: u32,
        paths: Vec<PointerPath>,
    },
}

struct Worker {
    rescan: bool,
    progress: Arc<Progress>,
    task: JoinHandle<Result<Outcome>>,
}

impl Drop for PointerScanner {
    fn drop(&mut self) {
        if let Some(worker) = &self.worker {
            worker.progress.cancel();
        }
    }
}

pub(super) struct PointerScanner {
    open: bool,
    target: String,
    kind: Kind,
    max_depth: usize,
    max_offset: String,
    static_only: bool,
    unaligned: bool,
    paths: Vec<PointerPath>,
    truncated_edges: bool,
    truncated_results: bool,
    truncated_search: bool,
    scanned_pid: Option<u32>,
    worker: Option<Worker>,
    error: Option<String>,
    copied: Option<usize>,
    added: Option<cheat_star::TableRecord>,
}

impl Default for PointerScanner {
    fn default() -> Self {
        Self {
            open: false,
            target: String::new(),
            kind: Kind::I32,
            max_depth: 4,
            max_offset: "1000".into(),
            static_only: true,
            unaligned: false,
            paths: Vec::new(),
            truncated_edges: false,
            truncated_results: false,
            truncated_search: false,
            scanned_pid: None,
            worker: None,
            error: None,
            copied: None,
            added: None,
        }
    }
}

fn parse_hex(text: &str, err: &'static str) -> Result<u64> {
    let raw = text.trim();
    let digits = raw
        .strip_prefix("0x")
        .or_else(|| raw.strip_prefix("0X"))
        .unwrap_or(raw);
    anyhow::ensure!(
        !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit()),
        tr(err)
    );
    u64::from_str_radix(digits, 16).context(tr(err))
}

impl PointerScanner {
    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn open_for(&mut self, address: u64, kind: Kind) {
        self.target = format!("{address:X}");
        self.kind = kind;
        self.error = None;
        self.open = true;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn cancel_worker(&mut self) {
        if let Some(worker) = &self.worker {
            worker.progress.cancel();
        }
    }

    fn start_scan(&mut self, session: Arc<Session>) -> Result<()> {
        let target = parse_hex(&self.target, "Expected hexadecimal address")?;
        anyhow::ensure!(target != 0, tr("Invalid target address"));
        let max_offset = parse_hex(&self.max_offset, "Invalid hexadecimal offset")?;
        let options = PointerScanOptions {
            max_depth: self.max_depth,
            max_offset,
            static_only: self.static_only,
            unaligned: self.unaligned,
            ..Default::default()
        };
        let pid = session.process().pid;
        let progress = Arc::new(Progress::default());
        let control = progress.clone();
        let task = thread::Builder::new()
            .name("pointer-scan".into())
            .spawn(move || {
                let res = session.scan_pointers(target, &options, &control)?;
                Ok(Outcome::Scan {
                    pid,
                    paths: res.paths,
                    truncated_edges: res.truncated_edges,
                    truncated_results: res.truncated_results,
                    truncated_search: res.truncated_search,
                })
            })?;
        self.worker = Some(Worker {
            rescan: false,
            progress,
            task,
        });
        self.error = None;
        Ok(())
    }

    fn start_rescan(&mut self, session: Arc<Session>) -> Result<()> {
        anyhow::ensure!(!self.paths.is_empty(), tr("No pointer scan results"));
        let target = parse_hex(&self.target, "Expected hexadecimal address")?;
        anyhow::ensure!(target != 0, tr("Invalid target address"));
        let paths = self.paths.clone();
        let pid = session.process().pid;
        let progress = Arc::new(Progress::default());
        let control = progress.clone();
        let task = thread::Builder::new()
            .name("pointer-rescan".into())
            .spawn(move || {
                let survived = session.rescan_pointers(&paths, target, &control)?;
                Ok(Outcome::Rescan {
                    pid,
                    paths: survived,
                })
            })?;
        self.worker = Some(Worker {
            rescan: true,
            progress,
            task,
        });
        self.error = None;
        Ok(())
    }

    pub fn poll(&mut self) {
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
                Ok(Ok(outcome)) => self.accept(outcome),
                Ok(Err(err)) => self.error = Some(crate::desktop::i18n::engine(&err)),
                Err(_) => self.error = Some(tr("Scan worker stopped unexpectedly").into()),
            }
        }
    }

    fn accept(&mut self, outcome: Outcome) {
        let (pid, paths) = match outcome {
            Outcome::Scan {
                pid,
                paths,
                truncated_edges,
                truncated_results,
                truncated_search,
            } => {
                self.truncated_edges = truncated_edges;
                self.truncated_results = truncated_results;
                self.truncated_search = truncated_search;
                (pid, paths)
            }
            // A rescan only narrows the original set, so keep its warnings.
            Outcome::Rescan { pid, paths } => (pid, paths),
        };
        self.scanned_pid = Some(pid);
        self.paths = paths;
        self.copied = None;
        self.error = None;
    }

    fn form(&mut self, ui: &mut Ui, session: Option<&Arc<Session>>) {
        if let Some(s) = session {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("PID {}", s.process().pid));
                if !self.paths.is_empty() && self.scanned_pid != Some(s.process().pid) {
                    ui.colored_label(
                        ACCENT,
                        tr("Previous pointer results preserved across reconnect. Enter the new target and click Rescan."),
                    );
                }
            });
        } else {
            ui.colored_label(MUTED, tr("Connect a process to scan or rescan pointers."));
        }

        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Target (hex)"));
            ui.add(
                TextEdit::singleline(&mut self.target)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(155.)
                    .hint_text(tr("e.g. 0x1234ABCD")),
            );
            ui.label(tr("Type"));
            crate::desktop::kind_picker(ui, "pointer-kind", &mut self.kind, 150.);
        });

        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Max depth"));
            ui.add(egui::DragValue::new(&mut self.max_depth).range(1..=7));
            ui.label(tr("Max offset (hex)"));
            ui.add(
                TextEdit::singleline(&mut self.max_offset)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(72.),
            );
            ui.checkbox(&mut self.static_only, tr("Static module roots only"));
            ui.checkbox(&mut self.unaligned, tr("Check every byte"));
        });

        let mut action = None;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(session.is_some(), Button::new(tr("Scan")))
                .clicked()
            {
                action = Some(false);
            }
            if ui
                .add_enabled(
                    session.is_some() && !self.paths.is_empty(),
                    Button::new(tr("Rescan")),
                )
                .clicked()
            {
                action = Some(true);
            }
        });
        if let (Some(rescan), Some(s)) = (action, session.cloned()) {
            let outcome = if rescan {
                self.start_rescan(s)
            } else {
                self.start_scan(s)
            };
            if let Err(err) = outcome {
                self.error = Some(crate::desktop::i18n::engine(&err));
            }
        }
    }

    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        session: Option<&Arc<Session>>,
    ) -> Option<cheat_star::TableRecord> {
        self.poll();
        if !self.open {
            return None;
        }
        let mut open = true;
        let viewport = ctx.content_rect();
        let default_size =
            vec2(620., 440.).min((viewport.size() - vec2(16., 16.)).max(vec2(320., 280.)));
        let default_pos = egui::pos2(
            (viewport.center().x - default_size.x * 0.5).max(viewport.left() + 4.),
            (viewport.center().y - default_size.y * 0.5).max(viewport.top() + 4.),
        );
        egui::Window::new(tr("Pointer scanner"))
            .default_pos(default_pos)
            .default_size(default_size)
            .min_size(vec2(500., 300.))
            .constrain_to(viewport)
            .fade_in(false)
            .fade_out(false)
            .frame(egui::Frame::window(&ctx.global_style()).fill(crate::desktop::SURFACE))
            .resizable(true)
            .collapsible(false)
            .open(&mut open)
            .show(ctx, |ui| {
                if let Some(job) = &self.worker {
                    ctx.request_repaint_after(Duration::from_millis(40));
                    ui.horizontal(|ui| {
                        let fraction = job.progress.fraction();
                        let (label, part) = if job.rescan {
                            (tr("Rescan"), fraction)
                        } else if fraction < 0.5 {
                            (tr("Indexing pointers"), fraction * 2.)
                        } else {
                            (tr("Search budget used"), fraction * 2. - 1.)
                        };
                        let bar_w = (ui.available_width() - 80.).max(160.);
                        ui.add(
                            egui::ProgressBar::new(part)
                                .desired_width(bar_w)
                                .text(format!("{label} {:.0}%", part * 100.)),
                        );
                        if ui.button(tr("Cancel")).clicked() {
                            job.progress.cancel();
                        }
                    });
                } else {
                    self.form(ui, session);
                }
                if let Some(reason) = &self.error {
                    ui.colored_label(Color32::LIGHT_RED, reason);
                }
                if self.scanned_pid.is_some() || !self.paths.is_empty() {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(localized_format!(
                            "{} paths",
                            "{} percorsi",
                            self.paths.len()
                        ));
                        if self.truncated_results {
                            ui.colored_label(AMBER, tr("Results truncated"));
                        }
                        if self.truncated_search {
                            ui.colored_label(AMBER, tr("Search budget exhausted"));
                        }
                        if self.truncated_edges {
                            ui.colored_label(AMBER, tr("Edge index truncated"));
                        }
                    });
                    if self.paths.is_empty() {
                        ui.weak(tr("No pointer paths found."));
                    } else {
                        let bytes = if self.kind.text() {
                            32
                        } else {
                            self.kind.width()
                        };
                        let list_h = (ui.available_height() - 4.).max(120.);
                        ScrollArea::both()
                            .id_salt("pointer-scanner-results")
                            .auto_shrink([false, false])
                            .min_scrolled_height(list_h)
                            .max_height(list_h)
                            .show_rows(ui, 24., self.paths.len(), |ui, range| {
                                for idx in range {
                                    let path = &self.paths[idx];
                                    let base = path.base_expression();
                                    let offsets: String = path
                                        .offsets
                                        .iter()
                                        .map(|o| format!("+{o:X}"))
                                        .collect::<Vec<_>>()
                                        .join("  ");
                                    let expr = path.expression();
                                    ui.push_id(idx, |ui| {
                                        ui.horizontal(|ui| {
                                            if ui.small_button(tr("Add to table")).clicked() {
                                                self.added = Some(path.to_record(
                                                    String::new(),
                                                    self.kind,
                                                    bytes,
                                                ));
                                            }
                                            let copy_label = if self.copied == Some(idx) {
                                                "✓"
                                            } else {
                                                tr("Copy")
                                            };
                                            if ui
                                                .small_button(copy_label)
                                                .on_hover_text(&expr)
                                                .clicked()
                                            {
                                                ui.ctx().copy_text(expr.clone());
                                                self.copied = Some(idx);
                                            }
                                            ui.label(
                                                RichText::new(format!("{base}   {offsets}"))
                                                    .monospace(),
                                            )
                                            .on_hover_text(&expr);
                                        });
                                    });
                                }
                            });
                    }
                }
            });
        if !open {
            self.open = false;
        }
        self.added.take()
    }
}

impl Scanner {
    pub(crate) fn open_pointer_scanner(&mut self, address: u64, kind: Kind) {
        self.pointers.open_for(address, kind);
    }

    pub(crate) fn pointer_dialog(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<cheat_star::TableRecord> {
        self.pointers.draw(ctx, self.session.as_ref())
    }

    pub(crate) fn pointers_open(&self) -> bool {
        self.pointers.is_open()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rescan_preserves_warnings_even_if_no_paths_survive() {
        let mut scanner = PointerScanner::default();
        let scan = |partial| Outcome::Scan {
            pid: 1,
            paths: vec![PointerPath {
                module: None,
                root: 4096,
                base_offset: 4096,
                offsets: vec![8],
            }],
            truncated_edges: partial,
            truncated_results: partial,
            truncated_search: partial,
        };
        scanner.accept(scan(true));
        scanner.accept(Outcome::Rescan {
            pid: 2,
            paths: vec![],
        });
        assert!(scanner.paths.is_empty());
        assert_eq!(scanner.scanned_pid, Some(2));
        assert!(scanner.truncated_edges && scanner.truncated_results && scanner.truncated_search);
        scanner.accept(scan(false));
        assert!(
            !scanner.truncated_edges && !scanner.truncated_results && !scanner.truncated_search
        );
    }

    #[test]
    fn pointer_scanner_is_resizable_and_constrained_to_viewport() {
        use egui::{Event, Pos2, RawInput, Rect, Shape};

        let mut scanner = PointerScanner::default();
        scanner.open_for(0x7FFF_1234, Kind::I32);
        scanner.scanned_pid = Some(42);
        scanner.paths = (0..40)
            .map(|i| PointerPath {
                module: Some("game".into()),
                root: 0x40_0000,
                base_offset: 0x1000 + i * 8,
                offsets: vec![0x10, 0x20],
            })
            .collect();

        let run = |ctx: &egui::Context,
                   scanner: &mut PointerScanner,
                   size: egui::Vec2,
                   events: Vec<Event>| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                predicted_dt: 0.05,
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |_| {
                let _ = scanner.draw(ctx, None);
            });
            out.textures_delta.clear();
            out
        };

        // 760x480 viewport constraint check
        let small = vec2(760., 480.);
        let ctx_small = egui::Context::default();
        crate::desktop::style(&ctx_small);
        run(&ctx_small, &mut scanner, small, vec![]);
        run(&ctx_small, &mut scanner, small, vec![]);
        let rect_small = ctx_small
            .memory(|m| m.area_rect(egui::Id::new(Some(tr("Pointer scanner")))))
            .expect("pointer scanner rect at 760x480");
        assert!(
            Rect::from_min_size(Pos2::ZERO, small)
                .expand(1.0)
                .contains_rect(rect_small),
            "Pointer scanner must fit inside 760x480: {rect_small:?}"
        );

        // 1400x900 resize check
        let large = vec2(1400., 900.);
        let ctx = egui::Context::default();
        crate::desktop::style(&ctx);
        run(&ctx, &mut scanner, large, vec![]);
        let out_before = run(&ctx, &mut scanner, large, vec![]);
        let rect_before = ctx
            .memory(|m| m.area_rect(egui::Id::new(Some(tr("Pointer scanner")))))
            .unwrap();
        let first_base = scanner.paths[0].base_expression();
        let row_clip = |out: &egui::FullOutput| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text().contains(&first_base) => Some(s.clip_rect),
                    _ => None,
                })
                .expect("pointer path row")
        };
        let clip_before = row_clip(&out_before);

        let start = rect_before.right_bottom() - vec2(2., 2.);
        let end = start + vec2(320., 300.);
        run(&ctx, &mut scanner, large, vec![Event::PointerMoved(start)]);
        run(
            &ctx,
            &mut scanner,
            large,
            vec![
                Event::PointerMoved(start),
                Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        run(&ctx, &mut scanner, large, vec![Event::PointerMoved(end)]);
        run(
            &ctx,
            &mut scanner,
            large,
            vec![
                Event::PointerMoved(end),
                Event::PointerButton {
                    pos: end,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        run(&ctx, &mut scanner, large, vec![]);
        let out_after = run(&ctx, &mut scanner, large, vec![]);
        let rect_after = ctx
            .memory(|m| m.area_rect(egui::Id::new(Some(tr("Pointer scanner")))))
            .unwrap();
        let clip_after = row_clip(&out_after);
        assert!(
            rect_after.width() > 860. && rect_after.height() > 680.,
            "Pointer scanner must expand when resized, got {rect_after:?}"
        );
        assert!(
            clip_after.height() > clip_before.height() + 200. && clip_after.height() > 400.,
            "Pointer scanner results scroll area must grow past 180px: before={} after={}",
            clip_before.height(),
            clip_after.height()
        );
    }
}
