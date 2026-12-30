//! Non-blocking hardware watchpoint ("Find what writes / accesses") window.
use crate::desktop::i18n::tr;
use crate::desktop::{ACCENT, AMBER, INK, MUTED, SURFACE, TEXT};
use anyhow::Result;
use cheat_star::scan::{
    AccessWatcher, Kind, Session, WatchAccess, WatchHitEntry, WatchRegisters, WatchReport,
};
use eframe::egui::{self, Color32, Context, FontId, RichText, Sense, Ui, pos2, vec2};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(100);
const TRANSITION_POLL: Duration = Duration::from_millis(25);
const ROW_H: f32 = 20.;
const COUNT_W: f32 = 68.;
const ADDR_W: f32 = 216.;

/// Choose the largest hardware watchpoint width (`1 | 2 | 4 | 8`) that fits
/// `kind` and satisfies x86-64 natural alignment for `address`.
pub fn watch_size_for_kind(address: u64, kind: Kind) -> u8 {
    let mut size = match kind.width() {
        1 => 1u8,
        2 => 2,
        4 => 4,
        8 => 8,
        _ => 4,
    };
    while size > 1 && !address.is_multiple_of(u64::from(size)) {
        size /= 2;
    }
    size
}

fn kind_label(kind: WatchAccess) -> &'static str {
    match kind {
        WatchAccess::Write => tr("Writes"),
        WatchAccess::ReadWrite => tr("Accesses"),
        WatchAccess::Execute => tr("Execute"),
    }
}

fn format_hit_address(hit: &WatchHitEntry) -> String {
    match &hit.module_offset {
        Some(sym) => format!("{sym} ({:X})", hit.instruction_address),
        None => format!("{:016X}", hit.instruction_address),
    }
}

fn draw_cell(painter: &egui::Painter, x: f32, width: f32, y: f32, text: &str, color: Color32) {
    let mut job =
        egui::text::LayoutJob::simple_singleline(text.to_owned(), FontId::monospace(12.), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(1.));
    let galley = painter.layout_job(job);
    painter.galley(pos2(x, y - galley.size().y / 2.), galley, color);
}

struct PendingStart {
    session: Arc<Session>,
    address: u64,
    kind: WatchAccess,
    size: u8,
}

#[derive(Default)]
enum WatchState {
    #[default]
    Idle,
    Starting {
        rx: mpsc::Receiver<Result<AccessWatcher>>,
        cancel_on_ready: bool,
        close_after_stop: bool,
    },
    Running(AccessWatcher),
    Stopping {
        rx: mpsc::Receiver<(Option<WatchReport>, Result<()>)>,
        close_after_stop: bool,
    },
}

/// User action emitted by [`WatchpointWindow::draw`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchpointAction {
    OpenDisassembly(u64),
    FindAccessedAddresses(u64),
    Breakpoint(u64),
    GenerateAobTemplate(u64),
}

#[derive(Default)]
pub struct WatchpointWindow {
    open: bool,
    target_address: u64,
    target_kind: Option<WatchAccess>,
    target_size: u8,
    state: WatchState,
    pending_start: Option<PendingStart>,
    report: Option<WatchReport>,
    last_poll: Option<Instant>,
    selected_rip: Option<u64>,
    error: Option<String>,
    closed_error: Option<String>,
}

impl Drop for WatchpointWindow {
    fn drop(&mut self) {
        self.pending_start = None;
        match std::mem::take(&mut self.state) {
            WatchState::Idle => {}
            WatchState::Running(mut watcher) => {
                let _ = watcher.stop();
            }
            WatchState::Starting { rx, .. } => {
                if let Ok(Ok(mut watcher)) = rx.recv() {
                    let _ = watcher.stop();
                }
            }
            WatchState::Stopping { rx, .. } => {
                let _ = rx.recv();
            }
        }
    }
}

impl WatchpointWindow {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_busy(&self) -> bool {
        !matches!(self.state, WatchState::Idle) || self.pending_start.is_some()
    }

    /// Retrieve and clear any stop/detach error that occurred while closing or
    /// switching away from a watchpoint so the host app can display it.
    pub fn take_closed_error(&mut self) -> Option<String> {
        self.closed_error.take()
    }

    fn record_closed_error(&mut self, msg: String) {
        match &mut self.closed_error {
            Some(existing) => {
                existing.push_str(" · ");
                existing.push_str(&msg);
            }
            None => self.closed_error = Some(msg),
        }
    }

    fn spawn_start(&mut self, req: PendingStart) {
        let (tx, rx) = mpsc::channel();
        let spawn_res = thread::Builder::new()
            .name("watchpoint-start".into())
            .spawn(move || {
                let res = req.session.watch_access(req.address, req.kind, req.size);
                let _ = tx.send(res);
            });
        match spawn_res {
            Ok(_) => {
                self.state = WatchState::Starting {
                    rx,
                    cancel_on_ready: false,
                    close_after_stop: false,
                };
            }
            Err(err) => {
                self.state = WatchState::Idle;
                self.error = Some(crate::desktop::i18n::engine(&err.into()));
            }
        }
    }

    fn spawn_stop(&mut self, watcher: AccessWatcher, close_after_stop: bool) {
        let (tx, rx) = mpsc::channel();
        let slot = Arc::new(std::sync::Mutex::new(Some(watcher)));
        let slot_for_thread = Arc::clone(&slot);
        let spawn_res = thread::Builder::new()
            .name("watchpoint-stop".into())
            .spawn(move || {
                let mut watcher = slot_for_thread
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .take()
                    .expect("watcher slot populated");
                let res = watcher.stop();
                let final_report = (!close_after_stop).then(|| watcher.hits());
                let _ = tx.send((final_report, res));
            });
        match spawn_res {
            Ok(_) => {
                self.state = WatchState::Stopping {
                    rx,
                    close_after_stop,
                };
            }
            Err(err) => {
                // Fallback synchronously if thread spawning itself fails so no
                // target threads remain attached.
                let mut watcher = slot
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .take()
                    .expect("watcher slot still present after failed spawn");
                let stop_res = watcher.stop();
                let msg = match stop_res {
                    Err(stop_err) => crate::desktop::i18n::engine(&stop_err),
                    Ok(()) => crate::desktop::i18n::engine(&err.into()),
                };
                self.state = WatchState::Idle;
                if close_after_stop || !self.open {
                    self.record_closed_error(msg);
                } else {
                    self.report = Some(watcher.hits());
                    self.error = Some(msg);
                }
            }
        }
    }

    pub fn start(&mut self, session: Arc<Session>, address: u64, kind: WatchAccess, size: u8) {
        self.open = true;
        self.target_address = address;
        self.target_kind = Some(kind);
        self.target_size = size;
        self.report = None;
        self.last_poll = None;
        self.selected_rip = None;
        self.error = None;

        let req = PendingStart {
            session,
            address,
            kind,
            size,
        };
        match std::mem::take(&mut self.state) {
            WatchState::Idle => {
                self.pending_start = None;
                self.spawn_start(req);
            }
            WatchState::Running(watcher) => {
                self.pending_start = Some(req);
                self.spawn_stop(watcher, false);
            }
            WatchState::Starting { rx, .. } => {
                self.pending_start = Some(req);
                self.state = WatchState::Starting {
                    rx,
                    cancel_on_ready: true,
                    close_after_stop: false,
                };
            }
            WatchState::Stopping { rx, .. } => {
                self.pending_start = Some(req);
                self.state = WatchState::Stopping {
                    rx,
                    close_after_stop: false,
                };
            }
        }
    }

    pub fn stop(&mut self) {
        self.pending_start = None;
        match std::mem::take(&mut self.state) {
            WatchState::Idle => {}
            WatchState::Running(watcher) => {
                self.spawn_stop(watcher, false);
            }
            WatchState::Starting {
                rx,
                close_after_stop,
                ..
            } => {
                self.state = WatchState::Starting {
                    rx,
                    cancel_on_ready: true,
                    close_after_stop,
                };
            }
            WatchState::Stopping {
                rx,
                close_after_stop,
            } => {
                self.state = WatchState::Stopping {
                    rx,
                    close_after_stop,
                };
            }
        }
    }

    pub fn close(&mut self) {
        self.pending_start = None;
        self.open = false;
        self.report = None;
        self.last_poll = None;
        self.selected_rip = None;
        self.error = None;

        match std::mem::take(&mut self.state) {
            WatchState::Idle => {}
            WatchState::Running(watcher) => {
                self.spawn_stop(watcher, true);
            }
            WatchState::Starting { rx, .. } => {
                self.state = WatchState::Starting {
                    rx,
                    cancel_on_ready: true,
                    close_after_stop: true,
                };
            }
            WatchState::Stopping { rx, .. } => {
                self.state = WatchState::Stopping {
                    rx,
                    close_after_stop: true,
                };
            }
        }
    }

    /// Drive background attach/stop transitions and periodic hit snapshots.
    /// Called every frame even when the window is closed so closing errors are
    /// never dropped.
    pub fn poll_state(&mut self, ctx: &Context) {
        match std::mem::take(&mut self.state) {
            WatchState::Idle => {
                if let Some(next) = self.pending_start.take() {
                    self.spawn_start(next);
                    ctx.request_repaint_after(TRANSITION_POLL);
                }
            }
            WatchState::Starting {
                rx,
                cancel_on_ready,
                close_after_stop,
            } => match rx.try_recv() {
                Ok(Ok(watcher)) => {
                    if cancel_on_ready || close_after_stop || !self.open {
                        self.spawn_stop(watcher, close_after_stop || !self.open);
                        ctx.request_repaint_after(TRANSITION_POLL);
                    } else {
                        self.report = Some(watcher.hits());
                        self.last_poll = Some(Instant::now());
                        self.error = None;
                        self.state = WatchState::Running(watcher);
                        ctx.request_repaint();
                    }
                }
                Ok(Err(err)) => {
                    let msg = crate::desktop::i18n::engine(&err);
                    self.state = WatchState::Idle;
                    if !cancel_on_ready && !close_after_stop && self.open {
                        self.error = Some(msg);
                    }
                    if let Some(next) = self.pending_start.take() {
                        self.spawn_start(next);
                    }
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.state = WatchState::Starting {
                        rx,
                        cancel_on_ready,
                        close_after_stop,
                    };
                    ctx.request_repaint_after(TRANSITION_POLL);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    let msg = tr("Watchpoint worker stopped unexpectedly").to_owned();
                    self.state = WatchState::Idle;
                    if close_after_stop || !self.open {
                        self.record_closed_error(msg);
                    } else {
                        self.error = Some(msg);
                    }
                    if let Some(next) = self.pending_start.take() {
                        self.spawn_start(next);
                    }
                    ctx.request_repaint();
                }
            },
            WatchState::Running(watcher) => {
                let due = self.last_poll.is_none_or(|t| t.elapsed() >= POLL_INTERVAL);
                if due {
                    let snap = watcher.hits();
                    let active = snap.active;
                    if let Some(err) = &snap.error {
                        self.error = Some(crate::desktop::i18n::diagnostic(err));
                    }
                    self.report = Some(snap);
                    self.last_poll = Some(Instant::now());
                    if !active {
                        self.spawn_stop(watcher, false);
                        ctx.request_repaint_after(TRANSITION_POLL);
                        return;
                    }
                }
                if let Some(t) = self.last_poll {
                    ctx.request_repaint_after(POLL_INTERVAL.saturating_sub(t.elapsed()));
                }
                self.state = WatchState::Running(watcher);
            }
            WatchState::Stopping {
                rx,
                close_after_stop,
            } => match rx.try_recv() {
                Ok((final_report, stop_res)) => {
                    self.state = WatchState::Idle;
                    if !close_after_stop
                        && self.open
                        && self.pending_start.is_none()
                        && let Some(rep) = final_report
                    {
                        self.report = Some(rep);
                    }
                    if let Err(err) = stop_res {
                        let msg = crate::desktop::i18n::engine(&err);
                        if close_after_stop || !self.open || self.pending_start.is_some() {
                            self.record_closed_error(msg);
                        } else {
                            self.error = Some(msg);
                        }
                    }
                    if let Some(next) = self.pending_start.take() {
                        self.spawn_start(next);
                    }
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.state = WatchState::Stopping {
                        rx,
                        close_after_stop,
                    };
                    ctx.request_repaint_after(TRANSITION_POLL);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    let msg = tr("Watchpoint worker stopped unexpectedly").to_owned();
                    self.state = WatchState::Idle;
                    if close_after_stop || !self.open || self.pending_start.is_some() {
                        self.record_closed_error(msg);
                    } else {
                        self.error = Some(msg);
                    }
                    if let Some(next) = self.pending_start.take() {
                        self.spawn_start(next);
                    }
                    ctx.request_repaint();
                }
            },
        }
    }

    /// Render the watchpoint window. Returns an action when the user clicks
    /// "Open in Disassembly" or "Find out what addresses this instruction accesses".
    pub fn draw(&mut self, ctx: &Context) -> Option<WatchpointAction> {
        self.poll_state(ctx);
        if !self.open {
            return None;
        }

        let mut open = true;
        let mut action = None;
        let mut stop_clicked = false;
        let kind = self.target_kind.unwrap_or(WatchAccess::Write);
        let is_starting = matches!(self.state, WatchState::Starting { .. });
        let is_stopping = matches!(self.state, WatchState::Stopping { .. });
        let is_running = matches!(self.state, WatchState::Running(_));

        let viewport = ctx.content_rect();
        let default_size =
            vec2(696., 464.).min((viewport.size() - vec2(16., 16.)).max(vec2(320., 320.)));
        let default_pos = pos2(
            (viewport.center().x - default_size.x * 0.5).max(viewport.left() + 4.),
            (viewport.center().y - default_size.y * 0.5).max(viewport.top() + 4.),
        );
        let truncated = self.report.as_ref().is_some_and(|r| r.truncated);

        egui::Window::new(tr("Hardware watchpoint"))
            .default_pos(default_pos)
            .default_size(default_size)
            .min_size(vec2(580., 340.))
            .constrain_to(viewport)
            .fade_in(false)
            .fade_out(false)
            .frame(egui::Frame::window(&ctx.global_style()).fill(SURFACE))
            .resizable(true)
            .collapsible(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = vec2(6., 4.);
                ui.spacing_mut().button_padding = vec2(8., 3.);
                ui.spacing_mut().interact_size.y = 22.;

                let total_hits = self.report.as_ref().map_or(0, |r| r.total_hits);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{:016X}", self.target_address))
                            .monospace()
                            .color(ACCENT),
                    );
                    ui.separator();
                    ui.label(format!("{} · {} B", kind_label(kind), self.target_size));
                    ui.separator();
                    if is_starting {
                        ui.colored_label(AMBER, tr("Attaching…"));
                        ui.spinner();
                    } else if is_stopping {
                        ui.colored_label(AMBER, tr("Stopping…"));
                        ui.spinner();
                    } else if is_running {
                        ui.colored_label(AMBER, tr("Active"));
                    } else {
                        ui.colored_label(MUTED, tr("Stopped"));
                    }
                    ui.separator();
                    ui.label(localized_format!(
                        "Hits: {total_hits}",
                        "Eventi: {total_hits}"
                    ));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(is_running, egui::Button::new(tr("Stop")))
                            .clicked()
                        {
                            stop_clicked = true;
                        }
                    });
                });

                if let Some(err) = &self.error {
                    ui.colored_label(Color32::LIGHT_RED, err);
                }
                if truncated {
                    ui.colored_label(AMBER, tr("Hit table truncated (unique RIP limit reached)."));
                }

                ui.separator();

                let hits: &[WatchHitEntry] =
                    self.report.as_ref().map_or(&[], |r| r.hits.as_slice());

                // Keep selection auto-locked to the first hit once results appear,
                // and preserve that RIP even when hit counts reorder the table.
                if hits.is_empty() {
                    self.selected_rip = None;
                } else if self
                    .selected_rip
                    .is_none_or(|rip| !hits.iter().any(|h| h.rip == rip))
                {
                    self.selected_rip = Some(hits[0].rip);
                }
                let mut selected_rip = self.selected_rip;

                // Header row
                let (header, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
                let addr_w = ADDR_W + (header.width() - 680.).max(0.) * 0.35;
                let hp = ui.painter_at(header);
                let hx = header.left();
                let hy = header.center().y;
                draw_cell(&hp, hx + 6., COUNT_W - 8., hy, tr("Count"), MUTED);
                draw_cell(
                    &hp,
                    hx + COUNT_W + 4.,
                    addr_w - 8.,
                    hy,
                    tr("Address"),
                    MUTED,
                );
                let insn_x = hx + COUNT_W + addr_w + 4.;
                let insn_w = (header.right() - insn_x - 4.).max(60.);
                draw_cell(&hp, insn_x, insn_w, hy, tr("Instruction"), MUTED);

                // Reserve space for separator + action buttons + separator + Registers heading + 5 register rows.
                let footer_h = if selected_rip.is_some() { 188. } else { 104. };
                let hits_height = (ui.available_height() - footer_h).max(3. * ROW_H);
                let scroll = egui::ScrollArea::vertical()
                    .id_salt("watchpoint-hits")
                    .auto_shrink([false, false])
                    .min_scrolled_height(hits_height)
                    .max_height(hits_height);

                if hits.is_empty() {
                    scroll.show(ui, |ui| {
                        if is_starting {
                            ui.colored_label(MUTED, tr("Attaching…"));
                        } else if is_stopping {
                            ui.colored_label(MUTED, tr("Stopping…"));
                        } else if is_running {
                            ui.colored_label(MUTED, tr("Waiting for matching instructions…"));
                        } else if self.error.is_none() {
                            ui.colored_label(MUTED, tr("No matching instructions recorded."));
                        }
                    });
                } else {
                    scroll.show_rows(ui, ROW_H, hits.len(), |ui, row_range| {
                        ui.spacing_mut().item_spacing.y = 0.;
                        for idx in row_range {
                            let hit = &hits[idx];
                            let (rect, response) = ui.allocate_exact_size(
                                vec2(ui.available_width(), ROW_H),
                                Sense::click(),
                            );
                            let painter = ui.painter_at(rect);
                            let selected = selected_rip == Some(hit.rip);
                            let bg = if selected {
                                Color32::from_rgb(27, 54, 63)
                            } else if response.hovered() {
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
                                COUNT_W - 8.,
                                y,
                                &hit.count.to_string(),
                                if selected { ACCENT } else { AMBER },
                            );
                            let addr_text = format_hit_address(hit);
                            draw_cell(
                                &painter,
                                x + COUNT_W + 4.,
                                addr_w - 8.,
                                y,
                                &addr_text,
                                if selected { ACCENT } else { TEXT },
                            );
                            let ix = x + COUNT_W + addr_w + 4.;
                            let iw = (rect.right() - ix - 4.).max(60.);
                            let insn_text = if hit.instruction.is_empty() {
                                "??"
                            } else {
                                hit.instruction.as_str()
                            };
                            draw_cell(&painter, ix, iw, y, insn_text, TEXT);

                            if response.double_clicked() {
                                selected_rip = Some(hit.rip);
                                action = Some(WatchpointAction::OpenDisassembly(
                                    hit.instruction_address,
                                ));
                            } else if response.clicked() {
                                selected_rip = Some(hit.rip);
                            }
                            response.context_menu(|ui| {
                                if ui
                                    .button(tr("Find out what addresses this instruction accesses"))
                                    .clicked()
                                {
                                    selected_rip = Some(hit.rip);
                                    action = Some(WatchpointAction::FindAccessedAddresses(
                                        hit.instruction_address,
                                    ));
                                    ui.close();
                                }
                                if ui.button(tr("Open in Disassembly")).clicked() {
                                    selected_rip = Some(hit.rip);
                                    action = Some(WatchpointAction::OpenDisassembly(
                                        hit.instruction_address,
                                    ));
                                    ui.close();
                                }
                                if ui.button(tr("Set breakpoint")).clicked() {
                                    selected_rip = Some(hit.rip);
                                    action =
                                        Some(WatchpointAction::Breakpoint(hit.instruction_address));
                                    ui.close();
                                }
                                if ui.button(tr("AOB Injection template")).clicked() {
                                    selected_rip = Some(hit.rip);
                                    action = Some(WatchpointAction::GenerateAobTemplate(
                                        hit.instruction_address,
                                    ));
                                    ui.close();
                                }
                            });
                        }
                    });
                }

                self.selected_rip = selected_rip;
                let selected = self
                    .selected_rip
                    .and_then(|rip| hits.iter().find(|h| h.rip == rip));

                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            selected.is_some(),
                            egui::Button::new(tr("Find accessed addresses")),
                        )
                        .on_hover_text(tr("Find out what addresses this instruction accesses"))
                        .clicked()
                        && let Some(hit) = selected
                    {
                        action = Some(WatchpointAction::FindAccessedAddresses(
                            hit.instruction_address,
                        ));
                    }
                    if ui
                        .add_enabled(
                            selected.is_some(),
                            egui::Button::new(tr("Open in Disassembly")),
                        )
                        .clicked()
                        && let Some(hit) = selected
                    {
                        action = Some(WatchpointAction::OpenDisassembly(hit.instruction_address));
                    }
                    if ui
                        .add_enabled(selected.is_some(), egui::Button::new(tr("Copy")))
                        .clicked()
                        && let Some(hit) = selected
                    {
                        let line = format!(
                            "{}  {}  (count={}, tid={})",
                            format_hit_address(hit),
                            hit.instruction,
                            hit.count,
                            hit.last_tid
                        );
                        ui.ctx().copy_text(line);
                    }
                    if let Some(hit) = selected {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.colored_label(
                                MUTED,
                                format!("TID {} · DR{}", hit.last_tid, hit.slot),
                            );
                        });
                    }
                });

                ui.separator();
                ui.strong(tr("Registers"));
                if let Some(hit) = selected {
                    draw_registers(ui, &hit.registers);
                } else {
                    ui.colored_label(MUTED, tr("Select a hit row to inspect registers."));
                }
            });

        if !open {
            self.close();
        } else if stop_clicked {
            self.stop();
        }
        action
    }
}

pub(super) fn draw_registers(ui: &mut Ui, r: &WatchRegisters) {
    let pairs: [(&str, u64); 19] = [
        ("RAX", r.rax),
        ("RBX", r.rbx),
        ("RCX", r.rcx),
        ("RDX", r.rdx),
        ("RSI", r.rsi),
        ("RDI", r.rdi),
        ("RBP", r.rbp),
        ("RSP", r.rsp),
        ("R8", r.r8),
        ("R9", r.r9),
        ("R10", r.r10),
        ("R11", r.r11),
        ("R12", r.r12),
        ("R13", r.r13),
        ("R14", r.r14),
        ("R15", r.r15),
        ("RIP", r.rip),
        ("EFL", r.eflags),
        ("CS", r.cs),
    ];
    egui::Grid::new("watchpoint-regs")
        .spacing(vec2(10., 2.))
        .show(ui, |ui| {
            for row in pairs.chunks(4) {
                for &(name, val) in row {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.;
                        ui.add_sized(
                            [22., 14.],
                            egui::Label::new(
                                RichText::new(name)
                                    .font(FontId::monospace(11.))
                                    .color(MUTED),
                            )
                            .halign(egui::Align::LEFT),
                        );
                        ui.label(
                            RichText::new(format!("{val:016X}"))
                                .font(FontId::monospace(11.))
                                .color(TEXT),
                        );
                    });
                }
                ui.end_row();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use cheat_star::scan::WatchRegisters;
    use egui::{Event, FullOutput, OutputCommand, Pos2, RawInput, Rect, Shape};

    fn synthetic_hit(rip: u64, insn_addr: u64, insn: &str, count: u64, rax: u64) -> WatchHitEntry {
        WatchHitEntry {
            rip,
            instruction_address: insn_addr,
            instruction: insn.to_owned(),
            module_offset: Some(format!("game+{:X}", insn_addr & 0xFFFF)),
            slot: 0,
            count,
            last_tid: 4242,
            registers: WatchRegisters {
                rip,
                rsp: 0x7FFF_0000_1000,
                rbp: 0x7FFF_0000_1080,
                rax,
                rbx: 0x1111,
                rcx: 0x2222,
                rdx: 0x3333,
                rsi: 0x4444,
                rdi: 0x5555,
                r8: 0x8888,
                r9: 0x9999,
                r10: 0xAAAA,
                r11: 0xBBBB,
                r12: 0xCCCC,
                r13: 0xDDDD,
                r14: 0xEEEE,
                r15: 0xFFFF,
                eflags: 0x0246,
                cs: 0x33,
            },
        }
    }

    fn run_frame(
        ctx: &Context,
        win: &mut WatchpointWindow,
        size: egui::Vec2,
        events: Vec<Event>,
    ) -> FullOutput {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            predicted_dt: 0.09,
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            let _ = win.draw(ui.ctx());
        });
        output.textures_delta.clear();
        output
    }

    fn find_text_rect(output: &FullOutput, needle: &str) -> Option<(Rect, Rect)> {
        output.shapes.iter().find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == needle => {
                Some((Rect::from_min_size(t.pos, t.galley.size()), s.clip_rect))
            }
            _ => None,
        })
    }

    #[test]
    fn layout_fits_all_registers_at_760x480() {
        let ctx = Context::default();
        crate::desktop::style(&ctx);
        let hits: Vec<WatchHitEntry> = (0..10)
            .map(|i| {
                synthetic_hit(
                    0x401006 + i * 0x10,
                    0x401000 + i * 0x10,
                    "mov [rax], ebx",
                    100 - i,
                    0x1000 + i,
                )
            })
            .collect();
        let mut win = WatchpointWindow::default();
        win.open = true;
        win.target_address = 0x7FFF_1234;
        win.target_kind = Some(WatchAccess::Write);
        win.target_size = 4;
        win.error = Some("Diagnostic banner active simultaneously with truncation.".into());
        win.report = Some(WatchReport {
            address: 0x7FFF_1234,
            kind: WatchAccess::Write,
            size: 4,
            specs: Vec::new(),
            active: false,
            total_hits: 550,
            truncated: true,
            error: None,
            hits,
        });

        let viewport = Rect::from_min_size(Pos2::ZERO, vec2(760., 480.));
        run_frame(&ctx, &mut win, viewport.size(), vec![]);
        let out = run_frame(&ctx, &mut win, viewport.size(), vec![]);

        for reg in [
            "RAX", "RBX", "RCX", "RDX", "RSI", "RDI", "RBP", "RSP", "R8", "R9", "R10", "R11",
            "R12", "R13", "R14", "R15", "RIP", "EFL", "CS",
        ] {
            let (rect, clip) =
                find_text_rect(&out, reg).unwrap_or_else(|| panic!("missing register {reg}"));
            assert!(
                clip.contains_rect(rect.shrink(0.5)),
                "register {reg} clipped: rect={rect:?}, clip={clip:?}"
            );
            assert!(
                rect.top() >= viewport.top()
                    && rect.bottom() <= viewport.bottom()
                    && rect.left() >= viewport.left()
                    && rect.right() <= viewport.right(),
                "register {reg} outside 760x480 viewport: {rect:?}"
            );
        }
    }

    #[test]
    fn selection_stays_locked_when_hits_reorder() {
        let ctx = Context::default();
        crate::desktop::style(&ctx);
        let hit_a = synthetic_hit(0x401010, 0x40100A, "mov [rax], ecx", 10, 0xAAAA_1111);
        let hit_b = synthetic_hit(0x402020, 0x40201A, "add [rbx], edx", 5, 0xBBBB_2222);

        let mut win = WatchpointWindow::default();
        win.open = true;
        win.target_address = 0x7FFF_2000;
        win.target_kind = Some(WatchAccess::Write);
        win.target_size = 4;
        win.report = Some(WatchReport {
            address: 0x7FFF_2000,
            kind: WatchAccess::Write,
            size: 4,
            specs: Vec::new(),
            active: false,
            total_hits: 15,
            truncated: false,
            error: None,
            hits: vec![hit_a.clone(), hit_b.clone()],
        });

        assert_eq!(win.selected_rip, None);
        let size = vec2(760., 480.);
        run_frame(&ctx, &mut win, size, vec![]);
        let out1 = run_frame(&ctx, &mut win, size, vec![]);
        assert_eq!(win.selected_rip, Some(0x401010));
        assert!(
            find_text_rect(&out1, "00000000AAAA1111").is_some(),
            "first hit registers must be shown"
        );

        // Simulate hit_b overtaking hit_a in count and moving to index 0.
        let mut hit_b_higher = hit_b;
        hit_b_higher.count = 42;
        win.report.as_mut().unwrap().hits = vec![hit_b_higher, hit_a];

        let out2 = run_frame(&ctx, &mut win, size, vec![]);
        assert_eq!(
            win.selected_rip,
            Some(0x401010),
            "selection must stay locked to original RIP after reorder"
        );
        assert!(
            find_text_rect(&out2, "00000000AAAA1111").is_some(),
            "register inspector must stay locked to hit_a"
        );

        // Click the Copy button and verify it copies hit_a (not the new hits[0] hit_b).
        let (copy_rect, _) = find_text_rect(&out2, "Copy").expect("missing Copy button");
        let pos = copy_rect.center();
        run_frame(
            &ctx,
            &mut win,
            size,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let out_copy = run_frame(
            &ctx,
            &mut win,
            size,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let copied = out_copy
            .platform_output
            .commands
            .iter()
            .find_map(|c| match c {
                OutputCommand::CopyText(s) => Some(s.as_str()),
                _ => None,
            })
            .expect("expected CopyText command");
        assert!(
            copied.contains("40100A") && copied.contains("mov [rax], ecx"),
            "Copy must target locked hit_a, got: {copied}"
        );
    }

    #[test]
    fn stopped_empty_state_and_close_error_propagation() {
        let ctx = Context::default();
        crate::desktop::style(&ctx);
        let size = vec2(760., 480.);

        // 1. Stopped with 0 hits and no error must NOT say "Waiting…".
        let mut win = WatchpointWindow::default();
        win.open = true;
        win.target_address = 0x7FFF_3000;
        win.target_kind = Some(WatchAccess::Write);
        win.target_size = 4;
        win.report = Some(WatchReport {
            address: 0x7FFF_3000,
            kind: WatchAccess::Write,
            size: 4,
            specs: Vec::new(),
            active: false,
            total_hits: 0,
            truncated: false,
            error: None,
            hits: Vec::new(),
        });
        run_frame(&ctx, &mut win, size, vec![]);
        let out_idle = run_frame(&ctx, &mut win, size, vec![]);
        assert!(
            find_text_rect(&out_idle, "Waiting for matching instructions…").is_none(),
            "stopped window must not display Waiting…"
        );
        assert!(
            find_text_rect(&out_idle, "No matching instructions recorded.").is_some(),
            "stopped empty window should show recorded-none message"
        );

        // 2. Stopped with 0 hits and an error banner shows the error and neither empty hint.
        win.error = Some("Attach permission denied".into());
        let out_err = run_frame(&ctx, &mut win, size, vec![]);
        assert!(find_text_rect(&out_err, "Waiting for matching instructions…").is_none());
        assert!(find_text_rect(&out_err, "No matching instructions recorded.").is_none());
        assert!(find_text_rect(&out_err, "Attach permission denied").is_some());

        // 3. Closing/stopping with a simulated background error surfaces via take_closed_error().
        let (tx, rx) = mpsc::channel();
        tx.send((
            None,
            Err(anyhow::anyhow!("Simulated ptrace detach failure")),
        ))
        .unwrap();
        win.open = false;
        win.state = WatchState::Stopping {
            rx,
            close_after_stop: true,
        };
        win.poll_state(&ctx);
        let surfaced = win
            .take_closed_error()
            .expect("closing stop error must be surfaced, not dropped");
        assert!(
            surfaced.contains("Simulated ptrace detach failure"),
            "unexpected surfaced error: {surfaced}"
        );
        assert!(win.take_closed_error().is_none());
    }

    #[test]
    fn watchpoint_window_is_resizable_on_large_viewport() {
        let ctx = Context::default();
        crate::desktop::style(&ctx);
        let hits: Vec<WatchHitEntry> = (0..30)
            .map(|i| {
                synthetic_hit(
                    0x401006 + i * 0x10,
                    0x401000 + i * 0x10,
                    "mov [rax], ebx",
                    200 - i,
                    0x1000 + i,
                )
            })
            .collect();
        let mut win = WatchpointWindow::default();
        win.open = true;
        win.target_address = 0x7FFF_1234;
        win.target_kind = Some(WatchAccess::Write);
        win.target_size = 4;
        win.report = Some(WatchReport {
            address: 0x7FFF_1234,
            kind: WatchAccess::Write,
            size: 4,
            specs: Vec::new(),
            active: false,
            total_hits: 500,
            truncated: false,
            error: None,
            hits,
        });

        let viewport = vec2(1400., 900.);
        run_frame(&ctx, &mut win, viewport, vec![]);
        let out_before = run_frame(&ctx, &mut win, viewport, vec![]);
        let rect_before = ctx
            .memory(|m| m.area_rect(egui::Id::new(Some(tr("Hardware watchpoint")))))
            .expect("watchpoint window rect");
        let visible_hits_span = |out: &FullOutput| -> (usize, f32) {
            let mut count = 0usize;
            let mut min_y = f32::INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for s in &out.shapes {
                if let Shape::Text(t) = &s.shape
                    && t.galley.text() == "mov [rax], ebx"
                    && s.clip_rect.height() > 1.0
                {
                    count += 1;
                    min_y = min_y.min(s.clip_rect.top());
                    max_y = max_y.max(s.clip_rect.bottom());
                }
            }
            (count, (max_y - min_y).max(0.))
        };
        let (hits_before, span_before) = visible_hits_span(&out_before);

        let start = rect_before.right_bottom() - vec2(2., 2.);
        let end = start + vec2(300., 280.);
        run_frame(&ctx, &mut win, viewport, vec![Event::PointerMoved(start)]);
        run_frame(
            &ctx,
            &mut win,
            viewport,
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
        run_frame(&ctx, &mut win, viewport, vec![Event::PointerMoved(end)]);
        run_frame(
            &ctx,
            &mut win,
            viewport,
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
        run_frame(&ctx, &mut win, viewport, vec![]);
        let out_after = run_frame(&ctx, &mut win, viewport, vec![]);
        let rect_after = ctx
            .memory(|m| m.area_rect(egui::Id::new(Some(tr("Hardware watchpoint")))))
            .unwrap();
        assert!(
            rect_after.width() > 900. && rect_after.height() > 680.,
            "WatchpointWindow must expand when resized, got {rect_after:?}"
        );
        let (hits_after, span_after) = visible_hits_span(&out_after);
        assert!(
            hits_after > hits_before + 8 && span_after > span_before + 200. && span_after > 350.,
            "Watchpoint hit list must expand past 200px cap: before=({hits_before} rows, {span_before}px) after=({hits_after} rows, {span_after}px)"
        );
        let (cs_rect, cs_clip) = find_text_rect(&out_after, "CS").expect("CS register");
        assert!(
            rect_after.contains_rect(cs_rect) && cs_clip.contains_rect(cs_rect.shrink(0.5)),
            "Registers must stay visible inside resized watchpoint window"
        );
    }
}
