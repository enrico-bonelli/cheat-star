//! Non-blocking "Find out what addresses this instruction accesses" window.
use crate::desktop::i18n::tr;
use crate::desktop::{ACCENT, AMBER, INK, MUTED, SURFACE, TEXT};
use anyhow::Result;
use cheat_star::{
    Address, TableRecord,
    scan::{
        AccessedAddressEntry, InstructionAddressWatcher, InstructionWatchReport, Kind, Session,
    },
};
use eframe::egui::{self, Color32, Context, FontId, RichText, Sense, pos2, vec2};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(100);
const VALUE_POLL_INTERVAL: Duration = Duration::from_millis(500);
const TRANSITION_POLL: Duration = Duration::from_millis(25);
/// As many as the watcher can record, so every row gets its value.
const MAX_VALUE_SAMPLES: usize = 2048;
const MAX_DISSECT_COLUMNS: usize = 4;
const ROW_H: f32 = 20.;
const GRP_W: f32 = 38.;
const COUNT_W: f32 = 64.;
const ADDR_W: f32 = 152.;
const BASE_W: f32 = 152.;
const GROUP2_COLOR: Color32 = Color32::from_rgb(235, 118, 108);

/// User action emitted by [`InstructionAccessWindow::draw`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstructionAccessAction {
    OpenDisassembly(u64),
    BrowseMemory {
        address: u64,
        kind: Kind,
    },
    DissectStructures(Vec<u64>),
    AddToTable(Vec<TableRecord>),
    ScanCommonalities {
        instruction_label: String,
        group1: Vec<AccessedAddressEntry>,
        group2: Vec<AccessedAddressEntry>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DisplayType {
    #[default]
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
    I16,
    U16,
    I8,
    U8,
    Hex32,
    Hex64,
}

impl DisplayType {
    const ALL: [Self; 12] = [
        Self::I32,
        Self::U32,
        Self::I64,
        Self::U64,
        Self::F32,
        Self::F64,
        Self::I16,
        Self::U16,
        Self::I8,
        Self::U8,
        Self::Hex32,
        Self::Hex64,
    ];

    fn from_kind(kind: Kind) -> Self {
        match kind {
            Kind::I8 => Self::I8,
            Kind::U8 => Self::U8,
            Kind::I16 => Self::I16,
            Kind::U16 => Self::U16,
            Kind::I32 => Self::I32,
            Kind::U32 => Self::U32,
            Kind::I64 => Self::I64,
            Kind::U64 => Self::U64,
            Kind::F32 => Self::F32,
            Kind::F64 => Self::F64,
            _ => Self::I32,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::I32 => "4 Bytes",
            Self::U32 => "4 Bytes (unsigned)",
            Self::I64 => "8 Bytes",
            Self::U64 => "8 Bytes (unsigned)",
            Self::F32 => "Float",
            Self::F64 => "Double",
            Self::I16 => "2 Bytes",
            Self::U16 => "2 Bytes (unsigned)",
            Self::I8 => "Byte (signed)",
            Self::U8 => "Byte",
            Self::Hex32 => "Hex (4 B)",
            Self::Hex64 => "Hex (8 B)",
        }
    }

    fn width(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 | Self::Hex32 => 4,
            Self::I64 | Self::U64 | Self::F64 | Self::Hex64 => 8,
        }
    }

    fn table_kind(self) -> Kind {
        match self {
            Self::I8 => Kind::I8,
            Self::U8 => Kind::U8,
            Self::I16 => Kind::I16,
            Self::U16 => Kind::U16,
            Self::I32 => Kind::I32,
            Self::U32 | Self::Hex32 => Kind::U32,
            Self::I64 => Kind::I64,
            Self::U64 | Self::Hex64 => Kind::U64,
            Self::F32 => Kind::F32,
            Self::F64 => Kind::F64,
        }
    }

    fn format_bytes(self, bytes: &[u8]) -> String {
        if bytes.len() < self.width() {
            return "??".into();
        }
        match self {
            Self::I8 => format!("{}", bytes[0] as i8),
            Self::U8 => format!("{}", bytes[0]),
            Self::I16 => format!("{}", i16::from_le_bytes(bytes[..2].try_into().unwrap())),
            Self::U16 => format!("{}", u16::from_le_bytes(bytes[..2].try_into().unwrap())),
            Self::I32 => format!("{}", i32::from_le_bytes(bytes[..4].try_into().unwrap())),
            Self::U32 => format!("{}", u32::from_le_bytes(bytes[..4].try_into().unwrap())),
            Self::I64 => format!("{}", i64::from_le_bytes(bytes[..8].try_into().unwrap())),
            Self::U64 => format!("{}", u64::from_le_bytes(bytes[..8].try_into().unwrap())),
            Self::F32 => {
                let v = f32::from_le_bytes(bytes[..4].try_into().unwrap());
                if v.is_finite() {
                    format!("{v:.4}")
                        .trim_end_matches('0')
                        .trim_end_matches('.')
                        .to_owned()
                } else {
                    format!("{v}")
                }
            }
            Self::F64 => {
                let v = f64::from_le_bytes(bytes[..8].try_into().unwrap());
                if v.is_finite() {
                    format!("{v:.6}")
                        .trim_end_matches('0')
                        .trim_end_matches('.')
                        .to_owned()
                } else {
                    format!("{v}")
                }
            }
            Self::Hex32 => format!("{:08X}", u32::from_le_bytes(bytes[..4].try_into().unwrap())),
            Self::Hex64 => format!(
                "{:016X}",
                u64::from_le_bytes(bytes[..8].try_into().unwrap())
            ),
        }
    }
}

fn draw_cell(painter: &egui::Painter, x: f32, width: f32, y: f32, text: &str, color: Color32) {
    let mut job =
        egui::text::LayoutJob::simple_singleline(text.to_owned(), FontId::monospace(12.), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(1.));
    let galley = painter.layout_job(job);
    painter.galley(pos2(x, y - galley.size().y / 2.), galley, color);
}

fn sample_live_values(
    session: &Session,
    addresses: &[u64],
    display: DisplayType,
) -> Result<BTreeMap<u64, String>> {
    let width = display.width();
    let mut out = BTreeMap::new();
    for &addr in addresses.iter().take(MAX_VALUE_SAMPLES) {
        if addr == 0 {
            out.insert(addr, "??".into());
            continue;
        }
        match session.read_bytes(addr, width) {
            Ok(bytes) => {
                out.insert(addr, display.format_bytes(&bytes));
            }
            Err(_) => {
                out.insert(addr, "??".into());
            }
        }
    }
    Ok(out)
}

struct PendingStart {
    session: Arc<Session>,
    instruction_address: u64,
}

#[derive(Default)]
enum WatchState {
    #[default]
    Idle,
    Starting {
        rx: mpsc::Receiver<Result<InstructionAddressWatcher>>,
        cancel_on_ready: bool,
        close_after_stop: bool,
    },
    Running(InstructionAddressWatcher),
    Stopping {
        rx: mpsc::Receiver<(Option<InstructionWatchReport>, Result<()>)>,
        close_after_stop: bool,
    },
}

#[derive(Default)]
pub struct InstructionAccessWindow {
    open: bool,
    instruction_address: u64,
    state: WatchState,
    pending_start: Option<PendingStart>,
    report: Option<InstructionWatchReport>,
    last_poll: Option<Instant>,
    display: DisplayType,
    display_initialized: bool,
    use_base_for_dissect: bool,
    selected: BTreeSet<u64>,
    focused: Option<u64>,
    groups: BTreeMap<u64, u8>,
    values: BTreeMap<u64, String>,
    previous_values: BTreeMap<u64, String>,
    last_value_poll: Option<Instant>,
    pending_values: super::super::sampling::Pending<BTreeMap<u64, String>>,
    error: Option<String>,
    closed_error: Option<String>,
}

impl Drop for InstructionAccessWindow {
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

impl InstructionAccessWindow {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_busy(&self) -> bool {
        !matches!(self.state, WatchState::Idle) || self.pending_start.is_some()
    }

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

    fn apply_report(&mut self, report: InstructionWatchReport) {
        if !self.display_initialized {
            self.display = DisplayType::from_kind(report.suggested_kind);
            self.use_base_for_dissect = report.displacement != 0;
            self.display_initialized = true;
        }
        self.report = Some(report);
    }

    fn spawn_start(&mut self, req: PendingStart) {
        let (tx, rx) = mpsc::channel();
        let spawn_res = thread::Builder::new()
            .name("insn-watch-start".into())
            .spawn(move || {
                let res = req
                    .session
                    .watch_instruction_addresses(req.instruction_address);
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

    fn spawn_stop(&mut self, watcher: InstructionAddressWatcher, close_after_stop: bool) {
        let (tx, rx) = mpsc::channel();
        let slot = Arc::new(std::sync::Mutex::new(Some(watcher)));
        let slot_for_thread = Arc::clone(&slot);
        let spawn_res = thread::Builder::new()
            .name("insn-watch-stop".into())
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
                    self.apply_report(watcher.hits());
                    self.error = Some(msg);
                }
            }
        }
    }

    pub fn start(&mut self, session: Arc<Session>, instruction_address: u64) {
        self.open = true;
        self.instruction_address = instruction_address;
        self.report = None;
        self.last_poll = None;
        self.display_initialized = false;
        self.use_base_for_dissect = true;
        self.selected.clear();
        self.focused = None;
        self.groups.clear();
        self.values.clear();
        self.previous_values.clear();
        self.last_value_poll = None;
        self.pending_values.invalidate();
        self.error = None;

        let req = PendingStart {
            session,
            instruction_address,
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
        self.selected.clear();
        self.focused = None;
        self.groups.clear();
        self.values.clear();
        self.previous_values.clear();
        self.last_value_poll = None;
        self.pending_values.invalidate();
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
                        self.apply_report(watcher.hits());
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
                    self.apply_report(snap);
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
                        self.apply_report(rep);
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

    fn poll_values(&mut self, ctx: &Context, session: &Arc<Session>) {
        let Some(report) = &self.report else {
            return;
        };
        if report.entries.is_empty() {
            return;
        }
        let has_unsampled = report
            .entries
            .iter()
            .take(MAX_VALUE_SAMPLES)
            .any(|e| !self.values.contains_key(&e.address));
        let due = has_unsampled
            || self
                .last_value_poll
                .is_none_or(|t| t.elapsed() >= VALUE_POLL_INTERVAL);
        if due {
            let addrs: Vec<u64> = report
                .entries
                .iter()
                .take(MAX_VALUE_SAMPLES)
                .map(|e| e.address)
                .collect();
            let display = self.display;
            if let Some(res) = self.pending_values.poll(ctx, || {
                let session = Arc::clone(session);
                move || sample_live_values(&session, &addrs, display)
            }) {
                self.last_value_poll = Some(Instant::now());
                if let Ok(fresh) = res {
                    self.previous_values = std::mem::replace(&mut self.values, fresh);
                }
            }
        }
        if let Some(t) = self.last_value_poll {
            ctx.request_repaint_after(VALUE_POLL_INTERVAL.saturating_sub(t.elapsed()));
        }
    }

    pub fn draw(
        &mut self,
        ctx: &Context,
        session: &Arc<Session>,
    ) -> Option<InstructionAccessAction> {
        self.poll_state(ctx);
        if !self.open {
            return None;
        }
        self.poll_values(ctx, session);

        let mut open = true;
        let mut action = None;
        let mut stop_clicked = false;
        let mut display_changed = false;

        let is_starting = matches!(self.state, WatchState::Starting { .. });
        let is_stopping = matches!(self.state, WatchState::Stopping { .. });
        let is_running = matches!(self.state, WatchState::Running(_));

        let viewport = ctx.content_rect();
        let default_size =
            vec2(748., 496.).min((viewport.size() - vec2(16., 16.)).max(vec2(340., 340.)));
        let default_pos = pos2(
            (viewport.center().x - default_size.x * 0.5 + 24.).max(viewport.left() + 4.),
            (viewport.center().y - default_size.y * 0.5 + 24.).max(viewport.top() + 4.),
        );

        let truncated = self.report.as_ref().is_some_and(|r| r.truncated);
        let total_hits = self.report.as_ref().map_or(0, |r| r.total_hits);
        let header_site = self.report.as_ref().map_or_else(
            || format!("{:016X}", self.instruction_address),
            |r| match &r.module_offset {
                Some(sym) => format!("{sym} ({:X})", r.instruction_address),
                None => format!("{:016X}", r.instruction_address),
            },
        );
        let insn_text = self
            .report
            .as_ref()
            .map(|r| r.instruction.as_str())
            .unwrap_or("");

        egui::Window::new(tr("Accessed addresses"))
            .default_pos(default_pos)
            .default_size(default_size)
            .min_size(vec2(600., 360.))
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

                ui.horizontal(|ui| {
                    ui.label(RichText::new(&header_site).monospace().color(ACCENT));
                    if !insn_text.is_empty() {
                        ui.separator();
                        ui.label(RichText::new(insn_text).monospace().color(TEXT));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(is_running, egui::Button::new(tr("Stop")))
                            .clicked()
                        {
                            stop_clicked = true;
                        }
                    });
                });

                ui.horizontal_wrapped(|ui| {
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
                    let unique = self.report.as_ref().map_or(0, |r| r.entries.len());
                    ui.label(localized_format!(
                        "Addresses: {unique} · Hits: {total_hits}",
                        "Indirizzi: {unique} · Eventi: {total_hits}"
                    ));
                    ui.separator();
                    ui.label(tr("Display"));
                    let prev_display = self.display;
                    egui::ComboBox::from_id_salt("insn-access-display")
                        .width(124.)
                        .selected_text(tr(self.display.label()))
                        .show_ui(ui, |ui| {
                            for dt in DisplayType::ALL {
                                ui.selectable_value(&mut self.display, dt, tr(dt.label()));
                            }
                        });
                    if self.display != prev_display {
                        display_changed = true;
                    }
                });

                if let Some(err) = &self.error {
                    ui.colored_label(Color32::LIGHT_RED, err);
                }
                if truncated {
                    ui.colored_label(
                        AMBER,
                        tr("Address table truncated (unique address limit reached)."),
                    );
                }

                ui.separator();

                let entries: &[AccessedAddressEntry] =
                    self.report.as_ref().map_or(&[], |r| r.entries.as_slice());
                let show_base = entries
                    .iter()
                    .any(|e| e.base.is_some_and(|b| b != e.address));

                // Prune selection against current entries and auto-focus first hit.
                if entries.is_empty() {
                    self.selected.clear();
                    self.focused = None;
                    self.groups.clear();
                } else {
                    self.selected
                        .retain(|addr| entries.iter().any(|e| e.address == *addr));
                    self.groups
                        .retain(|addr, _| entries.iter().any(|e| e.address == *addr));
                    if self
                        .focused
                        .is_none_or(|addr| !entries.iter().any(|e| e.address == addr))
                    {
                        self.focused = Some(entries[0].address);
                        if self.selected.is_empty() {
                            self.selected.insert(entries[0].address);
                        }
                    }
                }

                // Header row
                let (header, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
                let hp = ui.painter_at(header);
                let hx = header.left();
                let hy = header.center().y;
                draw_cell(&hp, hx + 6., GRP_W - 6., hy, tr("Grp"), MUTED);
                let cnt_x = hx + GRP_W;
                draw_cell(&hp, cnt_x + 4., COUNT_W - 8., hy, tr("Count"), MUTED);
                draw_cell(
                    &hp,
                    cnt_x + COUNT_W + 4.,
                    ADDR_W - 8.,
                    hy,
                    tr("Address"),
                    MUTED,
                );
                let val_x = if show_base {
                    draw_cell(
                        &hp,
                        cnt_x + COUNT_W + ADDR_W + 4.,
                        BASE_W - 8.,
                        hy,
                        tr("Base"),
                        MUTED,
                    );
                    cnt_x + COUNT_W + ADDR_W + BASE_W + 4.
                } else {
                    cnt_x + COUNT_W + ADDR_W + 4.
                };
                let val_w = (header.right() - val_x - 4.).max(60.);
                draw_cell(&hp, val_x, val_w, hy, tr("Value"), MUTED);

                let footer_h = if self.focused.is_some() { 224. } else { 140. };
                let table_h = (ui.available_height() - footer_h).max(3. * ROW_H);
                let scroll = egui::ScrollArea::vertical()
                    .id_salt("insn-access-entries")
                    .auto_shrink([false, false])
                    .min_scrolled_height(table_h)
                    .max_height(table_h);

                let mut clicked_row: Option<(usize, u64, bool, bool)> = None;
                let mut double_clicked_addr: Option<u64> = None;
                let mut mark_group_from_menu: Option<(u64, Option<u8>)> = None;

                if entries.is_empty() {
                    scroll.show(ui, |ui| {
                        if is_starting {
                            ui.colored_label(MUTED, tr("Attaching…"));
                        } else if is_stopping {
                            ui.colored_label(MUTED, tr("Stopping…"));
                        } else if is_running {
                            ui.colored_label(MUTED, tr("Waiting for instruction executions…"));
                        } else if self.error.is_none() {
                            ui.colored_label(MUTED, tr("No accessed addresses recorded."));
                        }
                    });
                } else {
                    scroll.show_rows(ui, ROW_H, entries.len(), |ui, row_range| {
                        ui.spacing_mut().item_spacing.y = 0.;
                        for idx in row_range {
                            let entry = &entries[idx];
                            let (rect, response) = ui.allocate_exact_size(
                                vec2(ui.available_width(), ROW_H),
                                Sense::click(),
                            );
                            let painter = ui.painter_at(rect);
                            let is_sel = self.selected.contains(&entry.address);
                            let is_focus = self.focused == Some(entry.address);
                            let grp = self.groups.get(&entry.address).copied();
                            let bg = if is_focus {
                                Color32::from_rgb(27, 54, 63)
                            } else if is_sel {
                                Color32::from_rgb(24, 44, 52)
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
                            let (grp_txt, grp_col) = match grp {
                                Some(1) => ("G1", ACCENT),
                                Some(2) => ("G2", GROUP2_COLOR),
                                _ => ("—", MUTED),
                            };
                            draw_cell(&painter, x + 6., GRP_W - 6., y, grp_txt, grp_col);
                            let cx = x + GRP_W;
                            draw_cell(
                                &painter,
                                cx + 4.,
                                COUNT_W - 8.,
                                y,
                                &entry.count.to_string(),
                                if is_sel { ACCENT } else { AMBER },
                            );
                            draw_cell(
                                &painter,
                                cx + COUNT_W + 4.,
                                ADDR_W - 8.,
                                y,
                                &format!("{:016X}", entry.address),
                                if is_sel { ACCENT } else { TEXT },
                            );
                            let vx = if show_base {
                                let base_txt = entry
                                    .base
                                    .map_or_else(|| "—".into(), |b| format!("{b:016X}"));
                                draw_cell(
                                    &painter,
                                    cx + COUNT_W + ADDR_W + 4.,
                                    BASE_W - 8.,
                                    y,
                                    &base_txt,
                                    MUTED,
                                );
                                cx + COUNT_W + ADDR_W + BASE_W + 4.
                            } else {
                                cx + COUNT_W + ADDR_W + 4.
                            };
                            let vw = (rect.right() - vx - 4.).max(60.);
                            let val_txt = self
                                .values
                                .get(&entry.address)
                                .map(String::as_str)
                                .unwrap_or("…");
                            let changed = self
                                .previous_values
                                .get(&entry.address)
                                .is_some_and(|prev| prev != val_txt);
                            draw_cell(
                                &painter,
                                vx,
                                vw,
                                y,
                                val_txt,
                                if changed { AMBER } else { TEXT },
                            );

                            if response.double_clicked() {
                                double_clicked_addr = Some(entry.address);
                            } else if response.clicked() {
                                let (ctrl, shift) = ui.input(|i| {
                                    (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift)
                                });
                                clicked_row = Some((idx, entry.address, ctrl, shift));
                            }
                            response.context_menu(|ui| {
                                if ui.button(tr("Mark as Group 1")).clicked() {
                                    mark_group_from_menu = Some((entry.address, Some(1)));
                                    ui.close();
                                }
                                if ui.button(tr("Mark as Group 2")).clicked() {
                                    mark_group_from_menu = Some((entry.address, Some(2)));
                                    ui.close();
                                }
                                if grp.is_some() && ui.button(tr("Clear group")).clicked() {
                                    mark_group_from_menu = Some((entry.address, None));
                                    ui.close();
                                }
                                ui.separator();
                                if ui.button(tr("Dissect structure")).clicked() {
                                    let target = if self.use_base_for_dissect {
                                        entry.base.unwrap_or(entry.address)
                                    } else {
                                        entry.address
                                    };
                                    action = Some(InstructionAccessAction::DissectStructures(
                                        vec![target],
                                    ));
                                    ui.close();
                                }
                                if ui.button(tr("Browse memory")).clicked() {
                                    action = Some(InstructionAccessAction::BrowseMemory {
                                        address: entry.address,
                                        kind: self.display.table_kind(),
                                    });
                                    ui.close();
                                }
                                if ui.button(tr("Add to table")).clicked() {
                                    let kind = self.display.table_kind();
                                    action = Some(InstructionAccessAction::AddToTable(vec![
                                        record_for_entry(entry, kind),
                                    ]));
                                    ui.close();
                                }
                                if ui.button(tr("Copy address")).clicked() {
                                    ui.ctx().copy_text(format!("{:X}", entry.address));
                                    ui.close();
                                }
                            });
                        }
                    });
                }

                if let Some((menu_addr, new_grp)) = mark_group_from_menu {
                    let targets: Vec<u64> = if self.selected.contains(&menu_addr) {
                        self.selected.iter().copied().collect()
                    } else {
                        vec![menu_addr]
                    };
                    for addr in targets {
                        match new_grp {
                            Some(g) => {
                                self.groups.insert(addr, g);
                            }
                            None => {
                                self.groups.remove(&addr);
                            }
                        }
                    }
                }

                if let Some(addr) = double_clicked_addr {
                    self.selected.clear();
                    self.selected.insert(addr);
                    self.focused = Some(addr);
                    action = Some(InstructionAccessAction::BrowseMemory {
                        address: addr,
                        kind: self.display.table_kind(),
                    });
                } else if let Some((idx, addr, ctrl, shift)) = clicked_row {
                    if shift
                        && let Some(anchor_addr) = self.focused
                        && let Some(anchor_idx) =
                            entries.iter().position(|e| e.address == anchor_addr)
                    {
                        let lo = anchor_idx.min(idx);
                        let hi = anchor_idx.max(idx);
                        if !ctrl {
                            self.selected.clear();
                        }
                        for e in &entries[lo..=hi] {
                            self.selected.insert(e.address);
                        }
                        self.focused = Some(addr);
                    } else if ctrl {
                        if !self.selected.remove(&addr) {
                            self.selected.insert(addr);
                            self.focused = Some(addr);
                        } else if self.focused == Some(addr) {
                            self.focused = self.selected.iter().next().copied();
                        }
                    } else {
                        self.selected.clear();
                        self.selected.insert(addr);
                        self.focused = Some(addr);
                    }
                }

                let selected_entries: Vec<&AccessedAddressEntry> = entries
                    .iter()
                    .filter(|e| self.selected.contains(&e.address))
                    .collect();
                let focused_entry = self
                    .focused
                    .and_then(|addr| entries.iter().find(|e| e.address == addr));

                ui.separator();
                let (g1_entries, g2_entries, implicit_g2) =
                    partition_commonality_groups(entries, &self.groups);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            !selected_entries.is_empty(),
                            egui::Button::new(tr("Group 1")),
                        )
                        .on_hover_text(tr("Mark selected rows as Group 1 (e.g. player)"))
                        .clicked()
                    {
                        for e in &selected_entries {
                            self.groups.insert(e.address, 1);
                        }
                    }
                    if ui
                        .add_enabled(
                            !selected_entries.is_empty(),
                            egui::Button::new(tr("Group 2")),
                        )
                        .on_hover_text(tr("Mark selected rows as Group 2 (e.g. enemies)"))
                        .clicked()
                    {
                        for e in &selected_entries {
                            self.groups.insert(e.address, 2);
                        }
                    }
                    if ui
                        .add_enabled(!self.groups.is_empty(), egui::Button::new(tr("Clear groups")))
                        .clicked()
                    {
                        self.groups.clear();
                    }
                    let can_scan = !g1_entries.is_empty() && !g2_entries.is_empty();
                    let scan_label = if can_scan {
                        if implicit_g2 {
                            localized_format!(
                                "Scan commonalities (G1: {} vs rest: {})",
                                "Cerca differenze (G1: {} vs resto: {})",
                                g1_entries.len(),
                                g2_entries.len()
                            )
                        } else {
                            localized_format!(
                                "Scan commonalities (G1: {} vs G2: {})",
                                "Cerca differenze (G1: {} vs G2: {})",
                                g1_entries.len(),
                                g2_entries.len()
                            )
                        }
                    } else {
                        tr("Scan for commonalities").to_owned()
                    };
                    if ui
                        .add_enabled(can_scan, egui::Button::new(scan_label))
                        .on_hover_text(tr(
                            "Mark at least one row as Group 1 (and optionally others as Group 2; unmarked rows are used as Group 2 automatically)",
                        ))
                        .clicked()
                    {
                        let instruction_label = if insn_text.is_empty() {
                            header_site.clone()
                        } else {
                            format!("{header_site} · {insn_text}")
                        };
                        action = Some(InstructionAccessAction::ScanCommonalities {
                            instruction_label,
                            group1: g1_entries,
                            group2: g2_entries,
                        });
                    }
                });

                ui.horizontal_wrapped(|ui| {
                    let dissect_targets = collect_dissect_targets(
                        &selected_entries,
                        self.use_base_for_dissect,
                    );
                    let dissect_label = if dissect_targets.len() > 1 {
                        localized_format!(
                            "Dissect structure ({})",
                            "Disseziona struttura ({})",
                            dissect_targets.len()
                        )
                    } else {
                        tr("Dissect structure").to_owned()
                    };
                    if ui
                        .add_enabled(
                            !dissect_targets.is_empty(),
                            egui::Button::new(dissect_label),
                        )
                        .on_hover_text(tr(
                            "Select up to 4 addresses (Ctrl+click / Shift+click) to compare structures side by side",
                        ))
                        .clicked()
                    {
                        action = Some(InstructionAccessAction::DissectStructures(dissect_targets));
                    }
                    if show_base {
                        ui.checkbox(&mut self.use_base_for_dissect, tr("Use base"))
                            .on_hover_text(tr(
                                "Open Structure Dissect at the base register address instead of the field offset",
                            ));
                    }
                    if ui
                        .add_enabled(
                            focused_entry.is_some(),
                            egui::Button::new(tr("Browse memory")),
                        )
                        .clicked()
                        && let Some(entry) = focused_entry
                    {
                        action = Some(InstructionAccessAction::BrowseMemory {
                            address: entry.address,
                            kind: self.display.table_kind(),
                        });
                    }
                    if ui
                        .add_enabled(
                            !selected_entries.is_empty(),
                            egui::Button::new(tr("Add to table")),
                        )
                        .clicked()
                    {
                        let kind = self.display.table_kind();
                        let records = selected_entries
                            .iter()
                            .map(|e| record_for_entry(e, kind))
                            .collect();
                        action = Some(InstructionAccessAction::AddToTable(records));
                    }
                    if ui
                        .add_enabled(
                            !selected_entries.is_empty(),
                            egui::Button::new(tr("Copy")),
                        )
                        .clicked()
                    {
                        let text: String = selected_entries
                            .iter()
                            .map(|e| {
                                let val = self
                                    .values
                                    .get(&e.address)
                                    .map(String::as_str)
                                    .unwrap_or("??");
                                match e.base {
                                    Some(b) if b != e.address => format!(
                                        "{:016X}  base={:016X}  val={val}  (count={}, tid={})",
                                        e.address, b, e.count, e.last_tid
                                    ),
                                    _ => format!(
                                        "{:016X}  val={val}  (count={}, tid={})",
                                        e.address, e.count, e.last_tid
                                    ),
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        ui.ctx().copy_text(text);
                    }
                    if ui.button(tr("Open in Disassembly")).clicked() {
                        action = Some(InstructionAccessAction::OpenDisassembly(
                            self.instruction_address,
                        ));
                    }
                });

                ui.separator();
                ui.horizontal(|ui| {
                    ui.strong(tr("Registers"));
                    if let Some(entry) = focused_entry {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.colored_label(MUTED, format!("TID {}", entry.last_tid));
                        });
                    }
                });
                if let Some(entry) = focused_entry {
                    super::watchpoint::draw_registers(ui, &entry.registers);
                } else {
                    ui.colored_label(MUTED, tr("Select a hit row to inspect registers."));
                }
            });

        if display_changed {
            self.values.clear();
            self.previous_values.clear();
            self.last_value_poll = None;
            self.pending_values.invalidate();
            ctx.request_repaint();
        }
        if !open {
            self.close();
        } else if stop_clicked {
            self.stop();
        }
        action
    }
}

fn collect_dissect_targets(entries: &[&AccessedAddressEntry], use_base: bool) -> Vec<u64> {
    let mut targets = Vec::new();
    for entry in entries {
        let addr = if use_base {
            entry.base.unwrap_or(entry.address)
        } else {
            entry.address
        };
        if addr != 0 && !targets.contains(&addr) {
            targets.push(addr);
            if targets.len() >= MAX_DISSECT_COLUMNS {
                break;
            }
        }
    }
    targets
}

fn partition_commonality_groups(
    entries: &[AccessedAddressEntry],
    groups: &BTreeMap<u64, u8>,
) -> (Vec<AccessedAddressEntry>, Vec<AccessedAddressEntry>, bool) {
    let mut g1 = Vec::new();
    let mut g2 = Vec::new();
    let mut unmarked = Vec::new();
    for entry in entries {
        match groups.get(&entry.address).copied() {
            Some(1) => g1.push(entry.clone()),
            Some(2) => g2.push(entry.clone()),
            _ => unmarked.push(entry.clone()),
        }
    }
    if !g1.is_empty() && g2.is_empty() && !unmarked.is_empty() {
        (g1, unmarked, true)
    } else if g1.is_empty() && !g2.is_empty() && !unmarked.is_empty() {
        (unmarked, g2, true)
    } else {
        (g1, g2, false)
    }
}

fn record_for_entry(entry: &AccessedAddressEntry, kind: Kind) -> TableRecord {
    TableRecord {
        description: format!("{:X}", entry.address),
        address: Address {
            location: entry.address,
            kind,
            bytes: kind.width(),
        },
        base: None,
        offsets: Vec::new(),
        packed: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cheat_star::scan::WatchRegisters;

    fn sample_entry(address: u64, base: Option<u64>, count: u64) -> AccessedAddressEntry {
        AccessedAddressEntry {
            address,
            base,
            count,
            last_tid: 1001,
            registers: WatchRegisters::default(),
        }
    }

    #[test]
    fn collect_dissect_targets_respects_base_flag_dedup_and_cap() {
        let entries = [
            sample_entry(0x1018, Some(0x1000), 10),
            sample_entry(0x1028, Some(0x1000), 8), // duplicate base
            sample_entry(0x2018, Some(0x2000), 5),
            sample_entry(0x3018, None, 4),
            sample_entry(0x4018, Some(0x4000), 2),
            sample_entry(0x5018, Some(0x5000), 1),
        ];
        let refs: Vec<&AccessedAddressEntry> = entries.iter().collect();

        // With use_base=true, duplicates collapse and max 4 are returned.
        assert_eq!(
            collect_dissect_targets(&refs, true),
            vec![0x1000, 0x2000, 0x3018, 0x4000]
        );
        // With use_base=false, field addresses are used directly (max 4).
        assert_eq!(
            collect_dissect_targets(&refs, false),
            vec![0x1018, 0x1028, 0x2018, 0x3018]
        );
    }

    #[test]
    fn display_type_formats_numbers_floats_and_hex() {
        assert_eq!(
            DisplayType::I32.format_bytes(&(-42i32).to_le_bytes()),
            "-42"
        );
        assert_eq!(DisplayType::U32.format_bytes(&42u32.to_le_bytes()), "42");
        assert_eq!(
            DisplayType::F32.format_bytes(&12.5f32.to_le_bytes()),
            "12.5"
        );
        assert_eq!(
            DisplayType::F64.format_bytes(&3.25f64.to_le_bytes()),
            "3.25"
        );
        assert_eq!(
            DisplayType::Hex32.format_bytes(&0xDEAD_BEEFu32.to_le_bytes()),
            "DEADBEEF"
        );
        assert_eq!(DisplayType::I64.format_bytes(&[1, 2, 3]), "??");
    }

    #[test]
    fn partition_commonality_groups_handles_explicit_and_implicit_rest() {
        let entries = vec![
            sample_entry(0x1000, None, 5),
            sample_entry(0x2000, None, 4),
            sample_entry(0x3000, None, 3),
        ];

        // Marking only Group 1 uses all unmarked rows as Group 2 implicitly.
        let mut g_only1 = BTreeMap::new();
        g_only1.insert(0x1000, 1);
        let (g1, g2, implicit) = partition_commonality_groups(&entries, &g_only1);
        assert!(implicit);
        assert_eq!(g1.len(), 1);
        assert_eq!(g1[0].address, 0x1000);
        assert_eq!(g2.len(), 2);

        // Explicit Group 1 and Group 2 ignores unmarked rows.
        let mut g_both = BTreeMap::new();
        g_both.insert(0x1000, 1);
        g_both.insert(0x2000, 2);
        let (g1, g2, implicit) = partition_commonality_groups(&entries, &g_both);
        assert!(!implicit);
        assert_eq!(g1.len(), 1);
        assert_eq!(g2.len(), 1);
        assert_eq!(g2[0].address, 0x2000);
    }
}
