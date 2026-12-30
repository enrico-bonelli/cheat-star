//! Breakpoints and single steps in the running game.
use super::disasm::draw_cell;
use crate::desktop::i18n::{self, tr};
use crate::desktop::{ACCENT, AMBER, INK, MUTED, SURFACE, TEXT, sampling::Pending};
use anyhow::Result;
use cheat_star::scan::{
    CodeView, DebugCommand, DebugRegister, DebugSnapshot, GameDebugger, GpReg, MAX_BREAKPOINTS,
    Session, StopReason,
};
use eframe::egui::{
    self, Color32, Context, FontId, Key, Modifiers, RichText, Sense, Ui, pos2, vec2,
};
use std::sync::{Arc, mpsc};
use std::time::Duration;

const ROW: f32 = 20.;
const SIDE: f32 = 292.;
const CURRENT: Color32 = Color32::from_rgb(74, 62, 24);
const BREAKPOINT: Color32 = Color32::from_rgb(232, 92, 92);

const REGISTERS: [(&str, &str, DebugRegister); 18] = [
    ("RAX", "EAX", DebugRegister::General(GpReg::Rax)),
    ("RBX", "EBX", DebugRegister::General(GpReg::Rbx)),
    ("RCX", "ECX", DebugRegister::General(GpReg::Rcx)),
    ("RDX", "EDX", DebugRegister::General(GpReg::Rdx)),
    ("RSI", "ESI", DebugRegister::General(GpReg::Rsi)),
    ("RDI", "EDI", DebugRegister::General(GpReg::Rdi)),
    ("RBP", "EBP", DebugRegister::General(GpReg::Rbp)),
    ("RSP", "ESP", DebugRegister::General(GpReg::Rsp)),
    ("R8", "", DebugRegister::General(GpReg::R8)),
    ("R9", "", DebugRegister::General(GpReg::R9)),
    ("R10", "", DebugRegister::General(GpReg::R10)),
    ("R11", "", DebugRegister::General(GpReg::R11)),
    ("R12", "", DebugRegister::General(GpReg::R12)),
    ("R13", "", DebugRegister::General(GpReg::R13)),
    ("R14", "", DebugRegister::General(GpReg::R14)),
    ("R15", "", DebugRegister::General(GpReg::R15)),
    ("RIP", "EIP", DebugRegister::InstructionPointer),
    ("FLAGS", "FLAGS", DebugRegister::Flags),
];

type Values = [u64; REGISTERS.len()];

fn values(snapshot: &DebugSnapshot) -> Option<Values> {
    let regs = snapshot.registers.as_ref()?;
    Some(REGISTERS.map(|(_, _, register)| match register {
        DebugRegister::General(register) => register.read(regs),
        DebugRegister::InstructionPointer => regs.rip,
        DebugRegister::Flags => regs.eflags,
    }))
}

#[derive(Default)]
enum State {
    #[default]
    Closed,
    Starting(mpsc::Receiver<Result<GameDebugger>>),
    Running(GameDebugger),
    Stopping(mpsc::Receiver<Result<()>>),
}

#[derive(Default)]
pub struct DebuggerWindow {
    open: bool,
    state: State,
    /// To begin again once the last game has been left.
    next: Option<Arc<Session>>,
    /// Of the user, also before the debugger has started.
    breakpoints: Vec<u64>,
    snapshot: DebugSnapshot,
    /// Registers now and at the pause before.
    values: Option<Values>,
    before: Option<Values>,
    view: CodeView,
    loading: Pending<CodeView>,
    /// Pause that `view` belongs to or is being read for.
    seen: u64,
    waiting: bool,
    /// First instruction of the list.
    top: u64,
    selected: Option<u64>,
    /// A register and its new value.
    edit: Option<(usize, String)>,
    input: String,
    error: Option<String>,
    closed_error: Option<String>,
}

impl Drop for DebuggerWindow {
    fn drop(&mut self) {
        // The game must run again before this program ends.
        match std::mem::take(&mut self.state) {
            State::Starting(started) => drop(started.recv()),
            State::Stopping(stopped) => drop(stopped.recv()),
            State::Closed | State::Running(_) => {}
        }
    }
}

fn worker<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> mpsc::Receiver<Result<T>> {
    let (send, receive) = mpsc::channel();
    // If no thread can be started, the closed channel tells it.
    let _ = std::thread::Builder::new()
        .name("debugger".into())
        .spawn(move || send.send(work()));
    receive
}

impl DebuggerWindow {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn take_closed_error(&mut self) -> Option<String> {
        self.closed_error.take()
    }

    pub fn add_breakpoint(&mut self, session: Arc<Session>, address: u64) {
        if !self.open {
            let mut fresh = Self::default();
            fresh.open = true;
            std::mem::swap(&mut fresh.state, &mut self.state);
            std::mem::swap(&mut fresh.closed_error, &mut self.closed_error);
            *self = fresh;
        }
        self.error = None;
        if !self.breakpoints.contains(&address) {
            self.toggle(address);
        }
        if !matches!(self.state, State::Running(_) | State::Starting(_)) {
            self.next = Some(session);
        }
    }

    /// The same game was opened with other rights.
    pub fn access_changed(&mut self, session: &Arc<Session>) {
        match &mut self.state {
            State::Running(debugger) => debugger.set_session(session.clone()),
            State::Closed if self.next.is_none() => {}
            _ => self.close(),
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.next = None;
        self.breakpoints.clear();
        self.state = match std::mem::take(&mut self.state) {
            State::Running(mut debugger) => State::Stopping(worker(move || debugger.stop())),
            State::Starting(started) => State::Stopping(worker(move || {
                if let Ok(Ok(mut debugger)) = started.recv() {
                    debugger.stop()?;
                }
                Ok(())
            })),
            other => other,
        };
    }

    fn toggle(&mut self, address: u64) {
        if let Some(place) = self.breakpoints.iter().position(|at| *at == address) {
            self.breakpoints.remove(place);
        } else if self.breakpoints.len() < MAX_BREAKPOINTS {
            self.breakpoints.push(address);
        } else {
            self.error = Some(localized_format!(
                "At most {MAX_BREAKPOINTS} breakpoints are possible. Remove one first.",
                "Sono possibili al massimo {MAX_BREAKPOINTS} breakpoint. Toglilo prima da un’altra istruzione."
            ));
            return;
        }
        self.send(DebugCommand::Breakpoints(self.breakpoints.clone()));
    }

    fn send(&mut self, command: DebugCommand) {
        if let State::Running(debugger) = &self.state
            && let Err(err) = debugger.send(command)
        {
            self.error = Some(i18n::engine(&err));
        }
    }

    pub fn poll(&mut self, ctx: &Context) {
        self.state = match std::mem::take(&mut self.state) {
            State::Closed => match self.next.take() {
                Some(session) => {
                    ctx.request_repaint();
                    State::Starting(worker(move || GameDebugger::start(session)))
                }
                None => State::Closed,
            },
            State::Starting(started) => match started.try_recv() {
                Ok(Ok(debugger)) => {
                    let wanted = DebugCommand::Breakpoints(self.breakpoints.clone());
                    if let Err(err) = debugger.send(wanted) {
                        self.error = Some(i18n::engine(&err));
                    }
                    ctx.request_repaint();
                    State::Running(debugger)
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(25));
                    State::Starting(started)
                }
                failed => {
                    self.error = Some(match failed {
                        Ok(Err(err)) => i18n::engine(&err),
                        _ => tr("The debugger could not start").into(),
                    });
                    State::Closed
                }
            },
            State::Stopping(stopped) => match stopped.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(25));
                    State::Stopping(stopped)
                }
                ended => {
                    if let Ok(Err(err)) = ended {
                        self.closed_error = Some(i18n::engine(&err));
                    }
                    ctx.request_repaint();
                    State::Closed
                }
            },
            State::Running(debugger) => {
                self.look(ctx, &debugger);
                if self.snapshot.active {
                    State::Running(debugger)
                } else {
                    self.error = self.snapshot.error.as_deref().map(i18n::diagnostic);
                    self.breakpoints.clear();
                    State::Closed
                }
            }
        };
    }

    /// Take over what has happened in the game.
    fn look(&mut self, ctx: &Context, debugger: &GameDebugger) {
        self.snapshot = debugger.snapshot();
        if let Some(refused) = &self.snapshot.refused {
            self.error = Some(i18n::diagnostic(refused));
        }
        let pace = if self.snapshot.stepping { 10 } else { 50 };
        ctx.request_repaint_after(Duration::from_millis(pace));
        let Some(regs) = self.snapshot.registers else {
            return;
        };
        if self.seen != self.snapshot.revision {
            self.seen = self.snapshot.revision;
            self.before = self.values.take();
            self.values = values(&self.snapshot);
            self.edit = None;
            self.selected = Some(regs.rip);
            // Keep the list still while the next instructions are in it.
            let rows = &self.view.code;
            let place = rows.iter().position(|insn| insn.address == regs.rip);
            if place.is_none_or(|place| place + 8 > rows.len()) {
                self.top = regs.rip;
            }
            self.loading.invalidate();
            self.waiting = true;
            if self.snapshot.paused == Some(StopReason::Breakpoint) {
                let attention = egui::UserAttentionType::Informational;
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(attention));
            }
        }
        if self.waiting {
            let bits = if regs.cs == 0x23 { 32 } else { 64 };
            let read = || {
                let read = debugger.view(self.top, regs.rsp, bits);
                move || Ok(read())
            };
            if let Some(view) = self.loading.poll(ctx, read) {
                self.view = view.unwrap_or_default();
                self.waiting = false;
            }
        }
    }

    /// Returns an address to show in the memory viewer.
    pub fn draw(&mut self, ctx: &Context) -> Option<u64> {
        if !self.open {
            return None;
        }
        let mut open = true;
        let mut browse = None;
        let viewport = ctx.content_rect();
        let size = vec2(900., 560.).min((viewport.size() - vec2(16., 16.)).max(vec2(320., 320.)));
        let corner = (viewport.center() - size * 0.5).max(viewport.min + vec2(4., 4.));
        egui::Window::new(tr("Debugger"))
            .default_pos(corner)
            .default_size(size)
            .min_size(vec2(700., 400.).min(size))
            .constrain_to(viewport)
            .fade_in(false)
            .fade_out(false)
            .frame(egui::Frame::window(&ctx.global_style()).fill(SURFACE))
            .resizable(true)
            .collapsible(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = vec2(6., 5.);
                ui.spacing_mut().button_padding = vec2(8., 3.);
                self.controls(ui);
                self.breakpoint_bar(ui);
                if let Some(err) = &self.error {
                    ui.colored_label(Color32::LIGHT_RED, err);
                }
                ui.separator();
                if self.snapshot.paused.is_none() || self.values.is_none() {
                    self.running_hint(ui);
                    // Keep the size for the next pause.
                    ui.allocate_space(ui.available_size());
                    return;
                }
                let height = ui.available_height();
                ui.horizontal_top(|ui| {
                    let width = (ui.available_width() - SIDE - 8.).max(200.);
                    ui.allocate_ui(vec2(width, height), |ui| self.code(ui));
                    ui.allocate_ui(vec2(SIDE, height), |ui| {
                        ui.vertical(|ui| {
                            self.registers(ui);
                            ui.separator();
                            browse = self.stack(ui);
                        });
                    });
                });
            });
        if !open {
            self.close();
        }
        browse
    }

    fn controls(&mut self, ui: &mut Ui) {
        use DebugCommand::{Continue, Pause, RunTo, StepInto, StepOut, StepOver};
        let running = matches!(self.state, State::Running(_));
        let paused = running && self.snapshot.paused.is_some() && !self.snapshot.stepping;
        let typing = ui.ctx().egui_wants_keyboard_input();
        let key = |ui: &Ui, modifiers, key| {
            !typing && ui.ctx().input_mut(|i| i.consume_key(modifiers, key))
        };
        ui.horizontal_wrapped(|ui| {
            // Shift+F8 first, since F8 alone would match it as well.
            for (title, hint, modifiers, shortcut, command) in [
                (
                    "Step out",
                    "Run until the current function returns · Shift+F8",
                    Modifiers::SHIFT,
                    Key::F8,
                    Some(StepOut),
                ),
                (
                    "Step over",
                    "Run one instruction, and a called function as a whole · F8",
                    Modifiers::NONE,
                    Key::F8,
                    Some(StepOver),
                ),
                (
                    "Step into",
                    "Run one instruction, also into a called function · F7",
                    Modifiers::NONE,
                    Key::F7,
                    Some(StepInto),
                ),
                (
                    "Run to here",
                    "Run until the selected instruction · F4",
                    Modifiers::NONE,
                    Key::F4,
                    self.selected.map(RunTo),
                ),
                (
                    "Continue",
                    "Let the game run until the next breakpoint · F9",
                    Modifiers::NONE,
                    Key::F9,
                    Some(Continue),
                ),
            ]
            .into_iter()
            .rev()
            {
                let mut button = egui::Button::new(tr(title));
                if title == "Continue" && paused {
                    button = egui::Button::new(RichText::new(tr(title)).strong().color(INK))
                        .fill(ACCENT);
                }
                let clicked = ui
                    .add_enabled(paused && command.is_some(), button)
                    .on_hover_text(tr(hint))
                    .clicked();
                // `consume_key` would also take F8 with Shift for F8 alone.
                let shift = ui.input(|i| i.modifiers.shift);
                let pressed = shift == modifiers.shift && key(ui, modifiers, shortcut);
                if (clicked || pressed)
                    && paused
                    && let Some(command) = command
                {
                    self.error = None;
                    self.send(command);
                    ui.ctx().request_repaint_after(Duration::from_millis(5));
                }
            }
            if ui
                .add_enabled(running && !paused, egui::Button::new(tr("Pause")))
                .on_hover_text(tr("Stop the game wherever it is"))
                .clicked()
            {
                self.send(Pause);
            }
            ui.separator();
            let (color, text) = match (&self.state, self.snapshot.paused) {
                (State::Starting(_), _) => (AMBER, tr("Attaching…")),
                (State::Stopping(_), _) => (AMBER, tr("Stopping…")),
                (State::Closed, _) => (MUTED, tr("Stopped")),
                _ if self.snapshot.stepping => (AMBER, tr("A step is running…")),
                (_, None) => (ACCENT, tr("The game is running")),
                (_, Some(StopReason::Breakpoint)) => (AMBER, tr("Paused at a breakpoint")),
                (_, Some(_)) => (AMBER, tr("Paused")),
            };
            ui.colored_label(color, text);
            if paused {
                self.threads(ui);
            }
        });
    }

    fn threads(&mut self, ui: &mut Ui) {
        let State::Running(debugger) = &self.state else {
            return;
        };
        let mut chosen = self.snapshot.tid;
        egui::ComboBox::from_id_salt("debugger-thread")
            .selected_text(format!("Thread {}", chosen.unwrap_or_default()))
            .show_ui(ui, |ui| {
                for thread in &self.snapshot.threads {
                    let place = debugger.place(thread.rip);
                    let place = place.unwrap_or_else(|| format!("{:X}", thread.rip));
                    let title = format!("{} · {place}", thread.tid);
                    ui.selectable_value(&mut chosen, Some(thread.tid), title);
                }
            });
        if chosen != self.snapshot.tid
            && let Some(tid) = chosen
        {
            self.send(DebugCommand::SelectThread(tid));
        }
    }

    fn breakpoint_bar(&mut self, ui: &mut Ui) {
        if matches!(self.state, State::Closed | State::Stopping(_)) && self.next.is_none() {
            return;
        }
        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            ui.label(localized_format!(
                "Breakpoints ({} of {MAX_BREAKPOINTS})",
                "Breakpoint ({} di {MAX_BREAKPOINTS})",
                self.breakpoints.len()
            ));
            for at in &self.breakpoints {
                let hits = self.snapshot.breakpoints.iter().find(|(a, _)| a == at);
                let place = match &self.state {
                    State::Running(debugger) => debugger.place(*at),
                    _ => None,
                };
                let place = place.unwrap_or_else(|| format!("{at:X}"));
                let text = format!("{place} · {}×  ✖", hits.map_or(0, |(_, hits)| *hits));
                if ui
                    .button(RichText::new(text).monospace())
                    .on_hover_text(tr("Remove this breakpoint"))
                    .clicked()
                {
                    remove = Some(*at);
                }
            }
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.input)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(130.)
                    .hint_text(tr("Hex address")),
            );
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if ui.button(tr("Add")).clicked() || enter {
                match u64::from_str_radix(self.input.trim().trim_start_matches("0x"), 16) {
                    Ok(at) if at != 0 => {
                        self.error = None;
                        self.input.clear();
                        if !self.breakpoints.contains(&at) {
                            self.toggle(at);
                        }
                    }
                    _ => self.error = Some(tr("Enter a hexadecimal address").into()),
                }
            }
        });
        if let Some(at) = remove {
            self.error = None;
            self.toggle(at);
        }
    }

    fn running_hint(&self, ui: &mut Ui) {
        ui.add_space(12.);
        ui.vertical_centered(|ui| {
            ui.colored_label(
                MUTED,
                tr(
                    "The game pauses as a whole when it reaches a breakpoint. Do in it what makes the instruction run.",
                ),
            );
            ui.colored_label(
                MUTED,
                tr(
                    "Use a windowed game: a paused full-screen game may keep the mouse. Closing this window lets the game go on.",
                ),
            );
        });
    }

    fn code(&mut self, ui: &mut Ui) {
        let Some(rip) = self.snapshot.registers.map(|regs| regs.rip) else {
            return;
        };
        let place = match &self.state {
            State::Running(debugger) => debugger.place(rip),
            _ => None,
        };
        let title = place.map_or(format!("{rip:X}"), |place| format!("{place} · {rip:X}"));
        ui.vertical(|ui| {
            ui.label(RichText::new(title).monospace().color(ACCENT));
            let mut toggled = None;
            egui::ScrollArea::vertical()
                .id_salt(("debugger-code", self.top))
                .auto_shrink([false, false])
                .show_rows(ui, ROW, self.view.code.len(), |ui, rows| {
                    ui.spacing_mut().item_spacing.y = 0.;
                    for index in rows {
                        let insn = &self.view.code[index];
                        let size = vec2(ui.available_width(), ROW);
                        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                        let painter = ui.painter_at(rect);
                        let current = insn.address == rip;
                        let selected = self.selected == Some(insn.address);
                        let fill = if current {
                            CURRENT
                        } else if selected {
                            Color32::from_rgb(27, 54, 63)
                        } else if index % 2 == 0 {
                            SURFACE
                        } else {
                            INK
                        };
                        painter.rect_filled(rect, 0., fill);
                        let (x, y) = (rect.left(), rect.center().y);
                        if self.breakpoints.contains(&insn.address) {
                            painter.circle_filled(pos2(x + 9., y), 5., BREAKPOINT);
                        }
                        if current {
                            draw_cell(&painter, x + 17., 14., y, "▶", AMBER);
                        }
                        let digits = if self.view.bits == 32 { 8 } else { 12 };
                        let address = format!("{:0digits$X}", insn.address);
                        let color = if selected { ACCENT } else { MUTED };
                        draw_cell(&painter, x + 32., 104., y, &address, color);
                        let color = if insn.valid { TEXT } else { Color32::LIGHT_RED };
                        let text = format_line(insn);
                        let width = rect.right() - x - 142.;
                        draw_cell(&painter, x + 138., width, y, &text, color);
                        let gutter = response
                            .interact_pointer_pos()
                            .is_some_and(|pos| pos.x < x + 28.);
                        if response.double_clicked() || response.clicked() && gutter {
                            toggled = Some(insn.address);
                        } else if response.clicked() {
                            self.selected = Some(insn.address);
                        }
                        response.on_hover_text(tr(
                            "Click to select. Double-click, or click at the left edge, to set or remove a breakpoint.",
                        ));
                    }
                });
            if let Some(at) = toggled {
                self.error = None;
                self.toggle(at);
            }
        });
    }

    fn registers(&mut self, ui: &mut Ui) {
        let Some(values) = self.values else { return };
        let narrow = self.view.bits == 32;
        let digits = if narrow { 8 } else { 16 };
        ui.strong(tr("Registers"));
        let mut send = None;
        // Leave room for the stack.
        ui.spacing_mut().interact_size.y = 16.;
        egui::Grid::new("debugger-registers")
            .num_columns(2)
            .min_row_height(18.)
            .spacing(vec2(8., 1.))
            .show(ui, |ui| {
                let shown = REGISTERS.iter().enumerate();
                let shown = shown.filter(|(_, names)| !narrow || !names.1.is_empty());
                for (place, (index, (wide, short, register))) in shown.enumerate() {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.;
                        ui.spacing_mut().button_padding = vec2(1., 0.);
                        let name = if narrow { short } else { wide };
                        let font = FontId::monospace(11.);
                        let name = RichText::new(*name).font(font.clone()).color(MUTED);
                        ui.add_sized([22., 14.], egui::Label::new(name));
                        if let Some((edited, text)) = &mut self.edit
                            && *edited == index
                        {
                            let field = ui.add(
                                egui::TextEdit::singleline(text)
                                    .font(font)
                                    .margin(vec2(1., 0.))
                                    .desired_width(112.),
                            );
                            if field.lost_focus() {
                                if ui.input(|i| i.key_pressed(Key::Enter)) {
                                    send = Some((*register, text.clone()));
                                }
                                self.edit = None;
                            } else {
                                field.request_focus();
                            }
                            return;
                        }
                        let changed = self.before.is_some_and(|old| old[index] != values[index]);
                        let color = if changed { AMBER } else { TEXT };
                        let value = format!("{:0digits$X}", values[index]);
                        let text = RichText::new(&value).font(font).color(color);
                        if ui
                            .add(egui::Button::new(text).frame(false))
                            .on_hover_text(tr("Click to change it. Changed ones are yellow."))
                            .clicked()
                        {
                            self.edit = Some((index, value));
                        }
                    });
                    if place % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        if let Some((register, text)) = send {
            self.error = None;
            match u64::from_str_radix(text.trim().trim_start_matches("0x"), 16) {
                Ok(value) if !narrow || value <= u64::from(u32::MAX) => {
                    self.send(DebugCommand::SetRegister(register, value));
                }
                _ => self.error = Some(tr("Enter a hexadecimal number").into()),
            }
        }
    }

    fn stack(&self, ui: &mut Ui) -> Option<u64> {
        let mut browse = None;
        ui.strong(tr("Stack"));
        let digits = self.view.bits as usize / 4;
        egui::ScrollArea::vertical()
            .id_salt("debugger-stack")
            .auto_shrink([false, false])
            .show_rows(ui, 16., self.view.stack.len(), |ui, rows| {
                ui.spacing_mut().item_spacing.y = 0.;
                for slot in &self.view.stack[rows] {
                    let size = vec2(ui.available_width(), 16.);
                    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                    let mut text = format!("{:0digits$X}", slot.value);
                    if slot.returns {
                        text.push_str(" ↩");
                    }
                    if let Some(place) = &slot.place {
                        text.push(' ');
                        text.push_str(place);
                    }
                    let color = if slot.returns { ACCENT } else { TEXT };
                    let (x, y) = (rect.left(), rect.center().y);
                    draw_cell(&ui.painter_at(rect), x, rect.width(), y, &text, color);
                    let hint = localized_format!(
                        "{text}\nAt {:X}. Double-click to show it in the memory viewer. ↩ marks where a function returns to.",
                        "{text}\nA {:X}. Doppio clic per mostrarlo nel visualizzatore di memoria. ↩ indica dove ritorna una funzione.",
                        slot.address
                    );
                    if response.on_hover_text(hint).double_clicked() {
                        browse = Some(slot.address);
                    }
                }
            });
        browse
    }
}

fn format_line(insn: &cheat_star::scan::Instruction) -> String {
    match &insn.symbol {
        Some(symbol) => format!("{}  ; {symbol}", insn.text),
        None => insn.text.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{
        App,
        tests::{click, frame, label, shortcut},
    };
    use cheat_star::scan::Launched;
    use std::time::Instant;

    /// A program that runs the same few functions again and again, and an
    /// address in one of them.
    fn game() -> (Launched, Arc<Session>, u64) {
        let mut command = std::process::Command::new("yes");
        command.stdout(std::process::Stdio::null());
        let game = Launched::spawn(&mut command).unwrap();
        let session = Arc::new(game.attach().unwrap());
        // Code of its start does not run again. It takes about a millisecond.
        let stat = format!("/proc/{}/stat", session.process().pid);
        let worked = || -> u64 {
            let stat = std::fs::read_to_string(&stat).unwrap();
            let fields = stat.split_whitespace().skip(13).take(2);
            fields.map(|ticks| ticks.parse::<u64>().unwrap()).sum()
        };
        while worked() < 10 {
            std::thread::sleep(Duration::from_millis(5));
        }
        let debugger = GameDebugger::start(session.clone()).unwrap();
        let wait = |wanted: &dyn Fn(&DebugSnapshot) -> bool| {
            let deadline = Instant::now() + Duration::from_millis(500);
            while Instant::now() < deadline {
                let now = debugger.snapshot();
                if wanted(&now) {
                    return Some(now);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            None
        };
        // Look for an instruction that comes again.
        let address = (0..20).find_map(|_| {
            debugger.send(DebugCommand::Pause).unwrap();
            let at = wait(&|now| now.paused.is_some())?.registers?.rip;
            debugger.send(DebugCommand::Breakpoints(vec![at])).unwrap();
            debugger.send(DebugCommand::Continue).unwrap();
            let again = wait(&|now| {
                now.paused == Some(StopReason::Breakpoint)
                    && now
                        .breakpoints
                        .first()
                        .is_some_and(|b| b.0 == at && b.1 > 0)
            });
            debugger.send(DebugCommand::Breakpoints(vec![])).unwrap();
            debugger.send(DebugCommand::Continue).unwrap();
            wait(&|now| now.paused.is_none());
            again.map(|_| at)
        });
        (game, session, address.unwrap())
    }

    #[test]
    fn a_game_is_paused_stepped_and_left() {
        let (_game, session, at) = game();
        let ctx = Context::default();
        let mut app = App::default();
        app.scanner.session = Some(session.clone());
        app.scanner.set_breakpoint(session.clone(), at);
        let wait = |app: &mut App, wanted: &dyn Fn(&DebuggerWindow) -> bool| {
            let started = Instant::now();
            loop {
                let output = frame(&ctx, app, vec![]);
                if wanted(&app.scanner.debugger) {
                    return output;
                }
                let state = &app.scanner.debugger.snapshot;
                assert!(
                    started.elapsed() < Duration::from_secs(20),
                    "{at:X} {state:X?}"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let stopped = |seen: u64| move |w: &DebuggerWindow| w.seen > seen && !w.waiting;
        wait(&mut app, &stopped(0));
        let output = wait(&mut app, &stopped(0));
        assert!(label(&output, "Paused at a breakpoint").is_some());
        let window = &app.scanner.debugger;
        assert_eq!(window.view.code[0].address, at);
        assert_eq!(window.view.stack.len(), 32);
        assert!(window.view.stack.iter().any(|slot| slot.returns));

        // While it is open, nothing else may change the code or watch it.
        let busy = session.watch_access(at & !7, cheat_star::scan::WatchAccess::Write, 8);
        assert!(busy.err().unwrap().to_string().contains("debugger is open"));

        let seen = window.seen;
        shortcut(&ctx, &mut app, Key::F8, Modifiers::NONE);
        wait(&mut app, &stopped(seen));
        let window = &app.scanner.debugger;
        assert_eq!(window.snapshot.paused, Some(StopReason::Step));
        assert_ne!(window.snapshot.registers.unwrap().rip, at);

        // This session may only read.
        let set = DebugCommand::SetRegister(DebugRegister::Flags, 0);
        app.scanner.debugger.send(set);
        assert!(app.scanner.debugger.error.take().is_some());

        let seen = app.scanner.debugger.seen;
        click(&ctx, &mut app, "Continue");
        wait(&mut app, &stopped(seen));
        assert!(app.scanner.debugger.snapshot.breakpoints[0].1 >= 2);

        // The game goes on without the window.
        app.scanner.debugger.close();
        wait(&mut app, &|w| matches!(w.state, State::Closed));
        assert_eq!(app.scanner.debugger.take_closed_error(), None);
        drop(
            session
                .watch_access(at & !7, cheat_star::scan::WatchAccess::Write, 8)
                .unwrap(),
        );
    }
}
