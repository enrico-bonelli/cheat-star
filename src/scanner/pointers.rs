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
        let mut close = false;
        let modal = egui::Modal::new("pointer-scanner".into()).show(ctx, |ui| {
            ui.set_width(560.);
            ui.horizontal(|ui| {
                ui.heading(tr("Pointer scanner"));
                close = ui.button(tr("Close")).clicked();
            });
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
                    ui.add(
                        egui::ProgressBar::new(part)
                            .desired_width(400.)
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
                    ScrollArea::both().max_height(180.).show_rows(
                        ui,
                        24.,
                        self.paths.len(),
                        |ui, range| {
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
                        },
                    );
                }
            }
        });
        if close || modal.should_close() {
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
}
