//! Memory browser bound to the current scanner session.
mod disasm;
mod grid;
mod watchpoint;
use crate::desktop::i18n::tr;
use crate::desktop::{ACCENT, INK, MUTED, SURFACE, TEXT, kind_picker, primary};
use anyhow::{Result, ensure};
use cheat_star::{
    Address, Record,
    scan::{
        Kind, Session, assemble_line,
        memory::{MemoryPage, ROW_BYTES},
        nop_bytes,
    },
};
use eframe::egui::{self, Align2, Color32, Context, FontId, Key, RichText, Sense, Ui, pos2, vec2};
use std::time::{Duration, Instant};
pub use watchpoint::{WatchpointWindow, watch_size_for_kind};

const INTERVAL: Duration = Duration::from_secs(1);
pub(super) const DEFAULT_PAGE: usize = 4096;
const MAX_END: u64 = !0xf;
const CHANGED: Color32 = Color32::from_rgb(255, 190, 94);

fn parse_hex_byte(input: &str) -> Result<u8> {
    let trimmed = input.trim();
    let digits = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    ensure!(
        (1..=2).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_hexdigit()),
        "Expected hexadecimal byte"
    );
    Ok(u8::from_str_radix(digits, 16)?)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Hex,
    Disassembly,
}

#[derive(Default)]
pub struct Viewer {
    open: bool,
    mode: Mode,
    origin: u64,
    page_size: Option<usize>,
    reveal: bool,
    pub draft: Option<super::watch::Draft>,
    pub request_writes: bool,
    pub wrote: bool,
    focus_value: bool,
    note: Option<String>,
    last_byte: String,
    last_value: String,
    paused: bool,
    input: String,
    selected: Option<u64>,
    kind: Kind,
    start: u64,
    pending: super::sampling::Pending<MemoryPage>,
    page: Option<MemoryPage>,
    previous: Option<MemoryPage>,
    last: Option<Instant>,
    disasm: disasm::View,
    error: Option<String>,
    edit_at: Option<u64>,
    edit_kind: Kind,
    edit_byte: String,
    edit_value: String,
    focus_edit: bool,
}

impl Viewer {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self) {
        self.open = true;
        self.last = None;
        self.disasm.last = None;
    }

    pub fn browse(&mut self, at: u64, kind: Kind) {
        self.open();
        self.kind = kind;
        self.jump(at);
    }

    pub fn browse_disasm(&mut self, at: u64) {
        self.open();
        if self.mode != Mode::Disassembly {
            self.mode = Mode::Disassembly;
            self.pending.invalidate();
            self.disasm.reset();
        }
        self.jump(at);
    }

    pub fn edit(&mut self, at: u64, kind: Kind) {
        if self.mode != Mode::Hex {
            self.mode = Mode::Hex;
            self.page = None;
            self.disasm.reset();
        }
        self.browse(at, kind);
        self.focus_value = true;
    }

    pub fn access_changed(&mut self) {
        self.pending.invalidate();
        self.disasm.clear_sample();
        self.last = None;
        self.page = None;
        self.previous = None;
        self.edit_at = None;
        self.error = None;
        self.note = None;
    }

    fn size(&self) -> usize {
        self.page_size.unwrap_or(DEFAULT_PAGE)
    }

    fn switch_mode(&mut self) {
        self.error = None;
        self.note = None;
        self.edit_at = None;
        self.focus_edit = false;
        self.focus_value = false;
        match self.mode {
            Mode::Hex => {
                self.disasm.invalidate();
                if let Some(at) = self.selected {
                    let origin = self.origin;
                    self.jump(at);
                    self.origin = origin;
                }
            }
            Mode::Disassembly => {
                self.pending.invalidate();
                if let Some(at) = self.selected {
                    self.start = at;
                    self.input = format!("{at:X}");
                    self.disasm.clear_sample();
                }
            }
        }
    }

    fn jump(&mut self, at: u64) -> bool {
        if self.mode == Mode::Disassembly && at == 0 {
            self.error = Some(crate::desktop::i18n::engine(
                &cheat_star::scan::AccessError::Missing(0).into(),
            ));
            return false;
        }
        if at >= MAX_END {
            self.error = Some(tr("Address too high to display a full row").into());
            return false;
        }
        self.disasm.pages.clear();
        self.origin = at;
        let start = if self.mode == Mode::Disassembly {
            at
        } else {
            (at & !0xf)
                .saturating_sub(3 * ROW_BYTES as u64)
                .min(MAX_END - self.size() as u64)
        };
        self.move_page(start, at);
        true
    }

    fn follow_target(&mut self, target: u64) {
        let prev = self.start;
        let pages = std::mem::take(&mut self.disasm.pages);
        if self.jump(target) {
            disasm::View::remember(&mut self.disasm.history, (prev, pages));
        } else {
            self.disasm.pages = pages;
        }
    }

    fn move_page(&mut self, start: u64, at: u64) {
        self.pending.invalidate();
        self.disasm.invalidate();
        self.disasm.assemble_input.clear();
        self.disasm.reselect = false;
        self.start = start;
        self.reveal = true;
        self.edit_at = None;
        self.note = None;
        self.focus_value = false;
        self.focus_edit = false;
        self.selected = Some(at);
        self.input = format!("{at:X}");
        self.error = None;
        self.previous = None;
        self.last = None;
    }

    fn navigate(&mut self, forward: bool) {
        if let Some(at) = self.selected {
            if self.mode == Mode::Disassembly {
                let next = if forward {
                    let Some(next) = self.disasm.next_page_start(self.start) else {
                        return;
                    };
                    disasm::View::remember(&mut self.disasm.pages, self.start);
                    next
                } else {
                    let Some(prev) = self.disasm.pages.pop() else {
                        return;
                    };
                    prev
                };
                self.move_page(next, next);
                return;
            }
            let step = self.size() as u64;
            let start = if forward {
                self.start.saturating_add(step).min(MAX_END - step)
            } else {
                self.start.saturating_sub(step)
            };
            self.move_page(start, start + (at - self.start));
        }
    }

    fn refresh(&mut self, ctx: &Context, session: &std::sync::Arc<Session>) {
        if self.selected.is_none() {
            return;
        }
        if self.mode == Mode::Disassembly {
            if let Some(outcome) =
                self.disasm
                    .refresh(ctx, session, self.start, self.selected, self.paused)
            {
                match outcome {
                    Ok(()) => {
                        if self.paused {
                            self.error = None;
                        }
                    }
                    Err(msg) => {
                        self.error = Some(msg);
                        self.paused = true;
                    }
                }
            }
            return;
        }
        if self
            .last
            .is_none_or(|t| !self.paused && t.elapsed() >= INTERVAL)
        {
            let size = self.size();
            let Some(result) = self.pending.poll(ctx, || {
                let session = session.clone();
                let start = self.start;
                move || session.memory_window(start, size)
            }) else {
                return;
            };
            match result {
                Ok(page) => {
                    if self.page.is_none() && self.paused {
                        self.error = None;
                    }
                    self.previous = self
                        .page
                        .replace(page)
                        .filter(|old| old.start() == self.start);
                }
                Err(err) => {
                    self.page = None;
                    self.previous = None;
                    let err = crate::desktop::i18n::engine(&err);
                    self.error = Some(localized_format!(
                        "Read stopped. {err:#}",
                        "Lettura interrotta. {err:#}"
                    ));
                    self.paused = true;
                }
            }
            self.last = Some(Instant::now());
        }
        if !self.paused {
            ctx.request_repaint_after(INTERVAL.saturating_sub(self.last.unwrap().elapsed()));
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, session: &Session) {
        ui.horizontal(|ui| {
            let p = session.process();
            if session.is_writable() {
                ui.colored_label(CHANGED, tr("Writable"));
            } else {
                ui.colored_label(ACCENT, tr("Read only"));
                if ui.button(tr("Enable writes")).clicked() {
                    self.request_writes = true;
                }
            }
            ui.separator();
            let previous_mode = self.mode;
            ui.selectable_value(&mut self.mode, Mode::Hex, tr("Hex"));
            ui.selectable_value(&mut self.mode, Mode::Disassembly, tr("Disassembly"));
            if self.mode != previous_mode {
                self.switch_mode();
            }
            ui.add_sized(
                [(ui.available_width() - 188.).max(40.), 26.],
                egui::Label::new(format!("{} · PID {}", p.name, p.pid))
                    .halign(egui::Align::Min)
                    .truncate(),
            )
            .on_hover_text(format!("{} · PID {}", p.name, p.pid));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(tr("Refresh")).clicked() {
                    self.last = None;
                    self.disasm.invalidate();
                }
                let mut auto = !self.paused;
                if ui.checkbox(&mut auto, "Auto · 1 s").changed() {
                    self.paused = !auto;
                }
            });
        });
        ui.horizontal(|ui| {
            ui.label(tr("Address"));
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.input)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(138.)
                    .hint_text(tr("Hex address")),
            );
            if primary(ui, tr("Go")).clicked()
                || (field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
            {
                match Address::parse(&self.input, Kind::U8, 1) {
                    Ok(addr) => {
                        self.jump(addr.location);
                    }
                    Err(err) => self.error = Some(crate::desktop::i18n::engine(&err)),
                }
            }
            if self.mode == Mode::Hex {
                let mut size = self.size();
                egui::ComboBox::from_id_salt("browser-page")
                    .width(78.)
                    .selected_text(format!("{} KiB", size / 1024))
                    .show_ui(ui, |ui| {
                        for kib in [1, 2, 4, 8, 16, 32, 64] {
                            ui.selectable_value(&mut size, kib * 1024, format!("{kib} KiB"));
                        }
                    });
                if size != self.size() {
                    self.page_size = Some(size);
                    if let Some(at) = self.selected {
                        let origin = self.origin;
                        self.jump(at);
                        self.origin = origin;
                    }
                }
            }
            if ui
                .add_enabled(
                    if self.mode == Mode::Disassembly {
                        !self.disasm.pages.is_empty()
                    } else {
                        self.start > 0
                    },
                    egui::Button::new(tr("Previous page")),
                )
                .clicked()
            {
                self.navigate(false);
            }
            if ui
                .add_enabled(
                    self.selected.is_some()
                        && if self.mode == Mode::Disassembly {
                            self.disasm.next_page_start(self.start).is_some()
                        } else {
                            self.start < MAX_END - self.size() as u64
                        },
                    egui::Button::new(tr("Next page")),
                )
                .clicked()
            {
                self.navigate(true);
            }
            if ui
                .add_enabled(
                    self.selected.is_some(),
                    egui::Button::new(tr("Copy address")),
                )
                .clicked()
                && let Some(at) = self.selected
            {
                ui.ctx().copy_text(format!("{at:X}"));
            }
        });
    }

    fn contents(&mut self, ui: &mut Ui, session: &Session) -> Option<Record> {
        if self.mode == Mode::Disassembly {
            if let Some(event) = self.disasm.draw(
                ui,
                self.start,
                self.selected,
                session.is_writable(),
                self.note.as_deref(),
                self.error.is_some(),
            ) {
                match event {
                    disasm::Event::Select(at) => {
                        if self.selected != Some(at) {
                            self.disasm.assemble_input.clear();
                        }
                        self.disasm.reselect = false;
                        self.note = None;
                        self.error = None;
                        self.selected = Some(at);
                        self.input = format!("{at:X}");
                        ui.ctx().request_repaint();
                    }
                    disasm::Event::Follow(target) => {
                        self.follow_target(target);
                        ui.ctx().request_repaint();
                    }
                    disasm::Event::Back => {
                        if let Some((prev, pages)) = self.disasm.history.pop() {
                            self.jump(prev);
                            self.disasm.pages = pages;
                            ui.ctx().request_repaint();
                        }
                    }
                    disasm::Event::Nop { address, expected } => {
                        let outcome = nop_bytes(expected.len()).and_then(|bytes| {
                            session.write_bytes_if_unchanged(address, &expected, &bytes)
                        });
                        self.note = None;
                        match outcome {
                            Ok(written) => {
                                self.error = None;
                                self.disasm.reselect = !written;
                                if written {
                                    self.note = Some(tr("Written").into());
                                    self.wrote = true;
                                }
                                self.pending.invalidate();
                                self.disasm.clear_sample();
                                self.last = None;
                                ui.ctx().request_repaint();
                            }
                            Err(err) => self.error = Some(crate::desktop::i18n::engine(&err)),
                        }
                    }
                    disasm::Event::Assemble {
                        address,
                        expected,
                        text,
                    } => {
                        self.note = None;
                        let assembled =
                            session
                                .pointer_width()
                                .map(|w| (w * 8) as u32)
                                .and_then(|bits| {
                                    assemble_line(address, &text, bits, &Default::default())
                                });
                        match assembled {
                            Err(err) => self.error = Some(crate::desktop::i18n::engine(&err)),
                            Ok(mut bytes) => {
                                if bytes.len() > expected.len() {
                                    self.error = Some(localized_format!(
                                        "Assembled instruction ({} bytes) is longer than the selected instruction ({} bytes)",
                                        "L’istruzione assemblata ({} byte) supera la lunghezza dell’istruzione selezionata ({} byte)",
                                        bytes.len(),
                                        expected.len()
                                    ));
                                } else {
                                    bytes.resize(expected.len(), 0x90);
                                    match session
                                        .write_bytes_if_unchanged(address, &expected, &bytes)
                                    {
                                        Ok(written) => {
                                            self.error = None;
                                            self.disasm.reselect = !written;
                                            if written {
                                                self.note = Some(tr("Written").into());
                                                self.wrote = true;
                                                self.disasm.assemble_input.clear();
                                            }
                                            self.pending.invalidate();
                                            self.disasm.clear_sample();
                                            self.last = None;
                                            ui.ctx().request_repaint();
                                        }
                                        Err(err) => {
                                            self.error = Some(crate::desktop::i18n::engine(&err))
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            return None;
        }
        let (Some(page), Some(at)) = (&self.page, self.selected) else {
            if self.error.is_none() {
                ui.label(tr("Enter a hexadecimal address or right-click a scan result or table row and choose Browse memory."));
            }
            return None;
        };
        if page.start() != self.start || page.size() != self.size() {
            // Keep the last grid visible with its own address labels, but
            // never preview or add a selection against the wrong bytes.
            grid::Grid {
                page,
                old: None,
                origin: self.origin,
                at,
                width: 0,
                writable: false,
                reveal: false,
            }
            .draw(ui);
            ui.spinner();
            return None;
        }
        let width = page.preview(at, self.kind).map_or(1, |(_, n)| n);
        let action = grid::Grid {
            page,
            old: self.previous.as_ref(),
            origin: self.origin,
            at,
            width,
            writable: session.is_writable(),
            reveal: std::mem::take(&mut self.reveal),
        }
        .draw(ui);
        let at = if let Some(clicked) = action.selected {
            self.note = None;
            self.focus_edit = false;
            self.focus_value = false;
            self.selected = Some(clicked);
            self.input = format!("{clicked:X}");
            self.error = None;
            ui.ctx().request_repaint();
            clicked
        } else {
            at
        };
        if action.copy {
            ui.ctx().copy_text(format!("{at:X}"));
        }
        self.focus_edit |= action.byte;
        self.focus_value |= action.value;
        let mut customize = action.add;
        let mut add = None;
        let mut available = false;
        let mut preview_text = None;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("{at:016X}"))
                    .monospace()
                    .color(ACCENT),
            );
            kind_picker(ui, "interpret", &mut self.kind, 174.);
            let preview = page.preview(at, self.kind);
            available = preview.is_some();
            preview_text = preview.as_ref().map(|(s, _)| s.clone());
            let value = preview.as_ref().map(|(s, _)| s.as_str());
            let label = match value {
                None => tr("Unavailable").to_owned(),
                Some("") => tr("(empty)").to_owned(),
                Some(s) => s.escape_debug().to_string(),
            };
            let button = egui::Button::new(RichText::new(&label).monospace()).truncate();
            if ui
                .add_sized([138., 26.], button)
                .on_hover_text(localized_format!(
                    "{label} · Click to copy value",
                    "{label} · Clic per copiare il valore"
                ))
                .clicked()
                && let Some(value) = value
            {
                ui.ctx().copy_text(value.to_owned());
            }
            if ui
                .add_enabled(
                    preview.is_some() && at != 0,
                    egui::Button::new(RichText::new(tr("Add to table")).strong().color(INK))
                        .fill(ACCENT),
                )
                .on_hover_text(tr(
                    "Add this absolute address and type to the current table",
                ))
                .clicked()
                && let Some((_, bytes)) = preview
            {
                add = Some(Record::direct(
                    String::new(),
                    Address {
                        location: at,
                        kind: self.kind,
                        bytes,
                    },
                ));
            }
            if ui
                .add_enabled(
                    at != 0 && page.byte(at).is_some(),
                    egui::Button::new(tr("Add as…")),
                )
                .clicked()
            {
                customize = true;
            }
        });
        let selected_byte = page.byte(at);
        if customize && at != 0 && selected_byte.is_some() {
            let bytes = page
                .preview(at, self.kind)
                .map_or_else(|| self.kind.width(), |(_, n)| n);
            self.draft = Some(super::watch::Draft::from_address(Address {
                location: at,
                kind: self.kind,
                bytes,
            }));
        }
        if session.is_writable()
            && let Some(byte) = selected_byte
        {
            let reset = self.edit_at != Some(at) || self.edit_kind != self.kind;
            let current_byte = format!("{byte:02X}");
            let current_value = preview_text.unwrap_or_default();
            if reset || self.edit_byte == self.last_byte {
                self.edit_byte.clone_from(&current_byte);
            }
            if reset || self.edit_value == self.last_value {
                self.edit_value.clone_from(&current_value);
            }
            self.last_byte = current_byte;
            self.last_value = current_value;
            self.edit_at = Some(at);
            self.edit_kind = self.kind;
            if ui
                .ctx()
                .input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F2))
            {
                self.focus_edit = true;
            }
            ui.horizontal(|ui| {
                ui.label(tr("Byte"));
                let byte_field = ui.add(
                    egui::TextEdit::singleline(&mut self.edit_byte)
                        .font(egui::TextStyle::Monospace)
                        .desired_width(48.)
                        .hint_text("FF"),
                );
                if std::mem::take(&mut self.focus_edit) {
                    crate::desktop::focus_text(&byte_field, &self.edit_byte);
                }
                if byte_field.changed() {
                    self.note = None;
                }
                let byte_enter = byte_field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if byte_field.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                    self.edit_byte.clone_from(&self.last_byte);
                    self.error = None;
                }
                if ui
                    .button(tr("Write byte"))
                    .on_hover_text(tr("Edit byte · F2"))
                    .clicked()
                    || byte_enter
                {
                    match parse_hex_byte(&self.edit_byte)
                        .and_then(|val| session.write_bytes(at, &[val]))
                    {
                        Ok(()) => {
                            self.error = None;
                            self.note = Some(tr("Written").into());
                            self.wrote = true;
                            self.last_byte.clone_from(&self.edit_byte);
                            self.pending.invalidate();
                            self.last = None;
                            ui.ctx().request_repaint();
                        }
                        Err(err) => self.error = Some(crate::desktop::i18n::engine(&err)),
                    }
                }
                ui.separator();
                ui.label(tr("Value"));
                let val_field = ui.add(
                    egui::TextEdit::singleline(&mut self.edit_value)
                        .font(egui::TextStyle::Monospace)
                        .desired_width(150.)
                        .hint_text(tr("Typed value")),
                );
                if std::mem::take(&mut self.focus_value) {
                    crate::desktop::focus_text(&val_field, &self.edit_value);
                }
                if val_field.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                    self.edit_value.clone_from(&self.last_value);
                    self.error = None;
                }
                if val_field.changed() {
                    self.note = None;
                }
                let val_enter = val_field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let write = ui.add_enabled(available, egui::Button::new(tr("Write value")));
                if (write.clicked() || val_enter)
                    && let Some((_, bytes)) = page.preview(at, self.kind)
                {
                    let target = Address {
                        location: at,
                        kind: self.kind,
                        bytes,
                    };
                    match session.write_watch(&target.into(), &Default::default(), &self.edit_value)
                    {
                        Ok(_) => {
                            self.error = None;
                            self.note = Some(tr("Written").into());
                            self.wrote = true;
                            self.last_value.clone_from(&self.edit_value);
                            self.pending.invalidate();
                            self.last = None;
                            ui.ctx().request_repaint();
                        }
                        Err(err) => self.error = Some(crate::desktop::i18n::engine(&err)),
                    }
                }
            });
        }
        if self.error.is_none() {
            let hint = if selected_byte.is_none() {
                tr("Selected byte unavailable. Choose a readable mapping.")
            } else if !available {
                tr(
                    "The value crosses a page or mapping boundary. Choose Go to center the page here.",
                )
            } else if self.kind.text() {
                tr(
                    "Text preview · up to 16 bytes or the first null terminator. Click the value to copy.",
                )
            } else {
                tr("Little-endian · Select a byte in either column. Click the value to copy.")
            };
            ui.horizontal_wrapped(|ui| {
                if let Some(note) = &self.note {
                    ui.colored_label(ACCENT, note);
                }
                ui.colored_label(CHANGED, tr("Changed"));
                ui.colored_label(MUTED, tr("??  Unavailable"));
                ui.small(hint);
            });
        }
        add
    }

    pub fn draw(&mut self, ctx: &Context, session: &std::sync::Arc<Session>) -> Option<Record> {
        if !self.open {
            return None;
        }
        let mut open = true;
        let mut add = None;
        egui::Window::new(tr("Memory viewer"))
            .default_pos(ctx.content_rect().center() - vec2(364., 253.))
            .fade_in(false)
            .fade_out(false)
            .frame(egui::Frame::window(&ctx.global_style()).fill(SURFACE))
            .resizable(false)
            .collapsible(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width(714.);
                ui.spacing_mut().item_spacing = vec2(6., 5.);
                ui.spacing_mut().button_padding = vec2(8., 4.);
                self.toolbar(ui, session);
                self.refresh(ctx, session);
                add = self.contents(ui, session);
                if let Some(err) = &self.error {
                    ui.colored_label(Color32::LIGHT_RED, err);
                }
            });
        if !open || add.is_some() {
            self.pending.invalidate();
            self.disasm.reset();
            self.open = false;
            self.page = None;
            self.previous = None;
            self.error = None;
            self.edit_at = None;
            self.focus_value = false;
            self.note = None;
            self.edit_byte.clear();
            self.edit_value.clear();
            self.focus_edit = false;
        }
        add
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "dom6")]
    use cheat_star::{dom6::Game, scan::Process};

    #[test]
    fn moving_keeps_the_last_grid_without_relabelling_bytes() {
        let image = cheat_star::scan::MemoryImage::parse(
            br#"{"pointer_size":8,"segments":[{"address":"1000","bytes":"2A"}]}"#,
        )
        .unwrap();
        let mut viewer = Viewer {
            page: Some(image.memory_page(0x1000).unwrap()),
            ..Default::default()
        };
        viewer.move_page(0x1010, 0x1010);
        let old = viewer.page.as_ref().unwrap();
        assert_eq!(old.start(), 0x1000);
        assert_eq!(old.byte(0x1000), Some(42));
        assert_eq!(old.byte(0x1010), None);
        assert_eq!(viewer.selected, Some(0x1010));
        assert!(viewer.last.is_none());
    }

    #[test]
    fn named_add_uses_the_selected_byte_and_preserves_the_browser() {
        use crate::desktop::{
            App,
            tests::{click, frame, label},
        };
        let mut child = cheat_star::scan::Launched::command("cat", &[]).unwrap();
        let ctx = Context::default();
        crate::desktop::style(&ctx);
        let mut app = App::default();
        app.scanner.session = Some(std::sync::Arc::new(child.attach().unwrap()));
        let viewer = &mut app.scanner.viewer;
        let img = cheat_star::scan::MemoryImage::parse(
            br#"{"pointer_size":8,"segments":[{"address":"401030","bytes":"7CAB00000000"}]}"#,
        )
        .unwrap();
        viewer.browse(0x401030, Kind::U16);
        viewer.paused = true;
        viewer.last = Some(Instant::now());
        viewer.page = Some(img.memory_window(viewer.start, DEFAULT_PAGE).unwrap());
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        assert!(label(&out, "Offset").is_some() && label(&out, "4 KiB").is_some());
        click(&ctx, &mut app, "AB");
        click(&ctx, &mut app, "Add as…");
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Optional");
        frame(&ctx, &mut app, vec![egui::Event::Text("Score".into())]);
        click(&ctx, &mut app, "Add to table");
        let entry = &app.doc.as_ref().unwrap().table.entries[0];
        assert_eq!(entry.description.value, "Score");
        assert_eq!(
            entry.direct_address().unwrap(),
            Address {
                location: 0x401031,
                kind: Kind::U16,
                bytes: 2
            }
        );
        assert!(app.scanner.viewer.is_open());
        child.stop().unwrap();
    }

    #[test]
    fn navigation_at_address_space_edges_never_wraps() {
        let mut viewer = Viewer::default();
        for at in [1, 0x1234, MAX_END - 1] {
            viewer.browse(at, Kind::U8);
            for forward in [true, true, false, false] {
                viewer.navigate(forward);
                assert!(
                    (viewer.start..viewer.start + viewer.size() as u64)
                        .contains(&viewer.selected.unwrap())
                );
            }
        }
        let previous = viewer.selected;
        assert!(!viewer.jump(u64::MAX));
        assert!(viewer.error.is_some());
        assert_eq!(viewer.selected, previous);

        // Disassembly mode rejects address 0 with a missing-address diagnostic
        // (not "Address too high...") and failed Follow jumps leave history untouched.
        viewer.mode = Mode::Disassembly;
        viewer.switch_mode();
        assert!(viewer.jump(0x401000));
        assert!(!viewer.jump(0));
        let err0 = viewer.error.as_deref().unwrap();
        assert!(err0.contains("Outside readable game data at 0"), "{err0}");
        assert!(!err0.contains("too high"), "{err0}");
        assert_eq!(viewer.start, 0x401000);
        assert_eq!(viewer.selected, Some(0x401000));
        assert!(viewer.disasm.history.is_empty());

        for bad in [0, u64::MAX] {
            viewer.follow_target(bad);
            assert!(viewer.disasm.history.is_empty());
            assert_eq!(viewer.start, 0x401000);
        }
        viewer.follow_target(0x402000);
        assert_eq!(viewer.start, 0x402000);
        assert_eq!(viewer.disasm.history, vec![(0x401000, vec![])]);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn viewer_live_hex_and_value_edit_requires_writable_session() {
        use std::{
            io::{BufRead, BufReader, Write},
            process::{Command, Stdio},
            sync::atomic::{AtomicI32, Ordering::SeqCst},
        };

        #[repr(align(4096))]
        struct RoPage([u8; 4096]);
        static RO: RoPage = RoPage([0x55; 4096]);

        if std::env::var_os("CHEAT_STAR_VIEWER_EDIT_FIXTURE").is_some() {
            let value = AtomicI32::new(0x1122_3344);
            println!(
                "\nready {} {}",
                value.as_ptr() as usize,
                std::ptr::from_ref(&RO.0).cast::<()>() as usize
            );
            let mut out = std::io::stdout().lock();
            for line in std::io::stdin().lock().lines() {
                let line = line.unwrap();
                match line.trim() {
                    "READ" => {
                        writeln!(out, "{}", value.load(SeqCst)).unwrap();
                        out.flush().unwrap();
                    }
                    "QUIT" => {
                        writeln!(out, "OK").unwrap();
                        out.flush().unwrap();
                        break;
                    }
                    _ => {}
                }
            }
            std::hint::black_box((&value, &RO));
            return;
        }

        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "desktop::memory::tests::viewer_live_hex_and_value_edit_requires_writable_session",
                "--nocapture",
            ])
            .env("CHEAT_STAR_VIEWER_EDIT_FIXTURE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let (addr, ro_addr) = lines
            .by_ref()
            .map(Result::unwrap)
            .find_map(|s| {
                let rest = s.strip_prefix("ready ")?;
                let (a, b) = rest.split_once(' ')?;
                Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?))
            })
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut child_read = || {
            writeln!(stdin, "READ").unwrap();
            stdin.flush().unwrap();
            lines.next().unwrap().unwrap().parse::<i32>().unwrap()
        };

        let process = cheat_star::scan::Process::by_pid(child.id()).unwrap();
        let ro_session = std::sync::Arc::new(process.attach().unwrap());
        let rw_session = std::sync::Arc::new(process.attach_writable().unwrap());

        let ctx = Context::default();
        crate::desktop::style(&ctx);
        let run_frame =
            |viewer: &mut Viewer, session: &std::sync::Arc<Session>, events: Vec<egui::Event>| {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(760., 480.),
                    )),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |_| {
                    assert!(viewer.draw(&ctx, session).is_none());
                });
                out.textures_delta.clear();
                out
            };
        let wait_loaded = |viewer: &mut Viewer, session: &std::sync::Arc<Session>| {
            for _ in 0..200 {
                let out = run_frame(viewer, session, vec![]);
                if viewer
                    .page
                    .as_ref()
                    .is_some_and(|p| p.start() == viewer.start)
                {
                    return out;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("viewer page load timeout")
        };
        let click_label = |viewer: &mut Viewer, session: &std::sync::Arc<Session>, text: &str| {
            let out = run_frame(viewer, session, vec![]);
            let pos = crate::desktop::tests::label(&out, text)
                .unwrap_or_else(|| panic!("missing {text}"));
            for pressed in [true, false] {
                run_frame(
                    viewer,
                    session,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        };

        let mut viewer = Viewer::default();
        viewer.browse(addr, Kind::I32);

        // Read-only session shows "Read only" and hides edit buttons.
        let out_ro = wait_loaded(&mut viewer, &ro_session);
        assert!(crate::desktop::tests::label(&out_ro, "Read only").is_some());
        assert!(crate::desktop::tests::label(&out_ro, "Write byte").is_none());
        assert!(crate::desktop::tests::label(&out_ro, "Write value").is_none());

        assert_eq!(viewer.page.as_ref().unwrap().size(), DEFAULT_PAGE);
        click_label(&mut viewer, &ro_session, "Enable writes");
        assert!(std::mem::take(&mut viewer.request_writes));
        viewer.access_changed();
        assert_eq!(viewer.selected, Some(addr));
        assert!(viewer.page.is_none());
        wait_loaded(&mut viewer, &rw_session);

        // Writable session shows "Writable" and inline edit controls.
        let out_rw = run_frame(&mut viewer, &rw_session, vec![]);
        assert!(crate::desktop::tests::label(&out_rw, "Writable").is_some());
        assert!(crate::desktop::tests::label(&out_rw, "Write byte").is_some());
        assert!(crate::desktop::tests::label(&out_rw, "Write value").is_some());

        // Write lowest byte 0x2A via Write byte.
        viewer.edit_byte = "0x2A".into();
        click_label(&mut viewer, &rw_session, "Write byte");
        assert!(viewer.error.is_none(), "{:?}", viewer.error);
        assert_eq!(child_read(), 0x1122_332A);

        // Write full i32 value via Write value.
        viewer.edit_value = "987654".into();
        click_label(&mut viewer, &rw_session, "Write value");
        assert!(viewer.error.is_none(), "{:?}", viewer.error);
        assert_eq!(child_read(), 987_654);

        // An automatic refresh must keep an unsent edit, even when the value changes.
        viewer.edit_value = "123".into();
        for _ in 0..100 {
            run_frame(&mut viewer, &rw_session, vec![]);
            if viewer.last_value == "987654" {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(viewer.last_value, "987654");
        assert_eq!(viewer.edit_value, "123");
        assert_eq!(child_read(), 987654);
        // Writing to a read-only mapping surfaces an error cleanly.
        viewer.browse(ro_addr, Kind::U8);
        wait_loaded(&mut viewer, &rw_session);
        viewer.edit_byte = "99".into();
        click_label(&mut viewer, &rw_session, "Write byte");
        assert!(viewer.error.is_some());

        writeln!(stdin, "QUIT").unwrap();
        stdin.flush().unwrap();
        assert_eq!(lines.next().unwrap().unwrap(), "OK");
        assert!(child.wait().unwrap().success());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn viewer_disassembly_mode_renders_selects_follows_goes_back_and_nops() {
        use std::{
            io::{BufRead, BufReader, Write},
            process::{Command, Stdio},
        };

        #[inline(never)]
        fn helper_fn(v: i32) -> i32 {
            std::hint::black_box(v.wrapping_mul(5).wrapping_add(3))
        }

        #[inline(never)]
        fn sample_fn(v: i32) -> i32 {
            std::hint::black_box(helper_fn(std::hint::black_box(v)).wrapping_add(1))
        }

        if std::env::var_os("CHEAT_STAR_VIEWER_DISASM_FIXTURE").is_some() {
            std::hint::black_box(sample_fn(std::hint::black_box(11)));
            // Writable code buffer: 48 89 E5 (mov rbp,rsp) | E8 05 00 00 00 (call +5) | C3 (ret)
            let mut rw_code: [u8; 16] = [
                0x48, 0x89, 0xE5, 0xE8, 0x05, 0x00, 0x00, 0x00, 0xC3, 0x90, 0x90, 0x90, 0x90, 0x90,
                0x90, 0x90,
            ];
            let fn_addr = sample_fn as fn(i32) -> i32 as usize;
            let rw_addr = rw_code.as_mut_ptr() as usize;
            println!("\nready {fn_addr:x} {rw_addr:x}");
            let mut out = std::io::stdout().lock();
            for line in std::io::stdin().lock().lines() {
                let line = line.unwrap();
                match line.trim() {
                    "CHANGE" | "RESTORE" | "INVALID" => {
                        rw_code[..3].copy_from_slice(match line.trim() {
                            "CHANGE" => &[0xC3, 0x90, 0xC3],
                            "INVALID" => &[0x06, 0x90, 0xC3],
                            _ => &[0x48, 0x89, 0xE5],
                        });
                        writeln!(out, "OK").unwrap();
                        out.flush().unwrap();
                    }
                    "BYTES" => {
                        writeln!(
                            out,
                            "{:02X} {:02X} {:02X}",
                            rw_code[0], rw_code[1], rw_code[2]
                        )
                        .unwrap();
                        out.flush().unwrap();
                    }
                    "QUIT" => {
                        writeln!(out, "OK").unwrap();
                        out.flush().unwrap();
                        break;
                    }
                    _ => {}
                }
            }
            std::hint::black_box(&rw_code);
            return;
        }

        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "desktop::memory::tests::viewer_disassembly_mode_renders_selects_follows_goes_back_and_nops",
                "--nocapture",
            ])
            .env("CHEAT_STAR_VIEWER_DISASM_FIXTURE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let (fn_addr, rw_addr) = lines
            .by_ref()
            .map(Result::unwrap)
            .find_map(|s| {
                let rest = s.strip_prefix("ready ")?;
                let (a, b) = rest.split_once(' ')?;
                Some((
                    u64::from_str_radix(a, 16).ok()?,
                    u64::from_str_radix(b, 16).ok()?,
                ))
            })
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();

        let process = cheat_star::scan::Process::by_pid(child.id()).unwrap();
        let rw_session = std::sync::Arc::new(process.attach_writable().unwrap());

        let ctx = Context::default();
        crate::desktop::style(&ctx);
        let run_frame = |viewer: &mut Viewer, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(760., 480.),
                )),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |_| {
                assert!(viewer.draw(&ctx, &rw_session).is_none());
            });
            out.textures_delta.clear();
            out
        };
        let wait_disasm = |viewer: &mut Viewer| {
            for _ in 0..200 {
                let out = run_frame(viewer, vec![]);
                if viewer.disasm.is_loaded_for(viewer.start) {
                    return out;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("disassembly load timeout")
        };
        let click_label = |viewer: &mut Viewer, text: &str| {
            let out = run_frame(viewer, vec![]);
            let pos = crate::desktop::tests::label(&out, text)
                .unwrap_or_else(|| panic!("missing {text}"));
            for pressed in [true, false] {
                run_frame(
                    viewer,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        };

        let mut viewer = Viewer::default();
        viewer.browse(fn_addr, Kind::U8);
        run_frame(&mut viewer, vec![]);

        // Switch to Disassembly mode via toolbar toggle.
        click_label(&mut viewer, "Disassembly");
        assert_eq!(viewer.mode, Mode::Disassembly);
        let out = wait_disasm(&mut viewer);
        assert!(crate::desktop::tests::label(&out, "Instruction").is_some());
        assert!(crate::desktop::tests::label(&out, "Follow target").is_some());
        assert!(crate::desktop::tests::label(&out, "NOP instruction").is_some());

        // Select a branch/call instruction in sample_fn, Follow target, then go Back.
        let branch = viewer
            .disasm
            .instructions
            .as_ref()
            .unwrap()
            .iter()
            .find(|i| i.branch_target.is_some())
            .expect("expected a branch/call instruction in sample_fn")
            .clone();
        let target = branch.branch_target.unwrap();
        click_label(&mut viewer, &format!("{:016X}", branch.address));
        assert_eq!(viewer.selected, Some(branch.address));

        click_label(&mut viewer, "Follow target");
        assert_eq!(viewer.start, target);
        assert_eq!(viewer.disasm.history, vec![(fn_addr, vec![])]);
        wait_disasm(&mut viewer);

        click_label(&mut viewer, "Back");
        assert_eq!(viewer.start, fn_addr);
        assert!(viewer.disasm.history.is_empty());
        wait_disasm(&mut viewer);

        // Follow succeeds synchronously, then the worker finds a missing mapping.
        viewer.follow_target(1);
        for _ in 0..200 {
            run_frame(&mut viewer, vec![]);
            if viewer.error.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(viewer.error.is_some() && viewer.paused);
        click_label(&mut viewer, "Back");
        assert_eq!(viewer.start, fn_addr);
        wait_disasm(&mut viewer);
        // Page history follows decoded boundaries, including variable-length instructions.
        let next = viewer.disasm.next_page_start(fn_addr).unwrap();
        click_label(&mut viewer, "Next page");
        assert_eq!(viewer.start, next);
        wait_disasm(&mut viewer);
        viewer.follow_target(fn_addr);
        wait_disasm(&mut viewer);
        click_label(&mut viewer, "Back");
        wait_disasm(&mut viewer);
        assert_eq!(viewer.start, next);
        click_label(&mut viewer, "Previous page");
        assert_eq!(viewer.start, fn_addr);
        wait_disasm(&mut viewer);

        // NOP on r-xp fails cleanly under conservative WritePolicy::PrivateData.
        click_label(&mut viewer, "NOP instruction");
        assert!(viewer.error.is_some(), "expected r-xp NOP to be rejected");

        // Jump to writable rw-p buffer, verify `mov rbp,rsp`, click NOP instruction,
        // and confirm 0x90 bytes are written and refreshed.
        viewer.jump(rw_addr);
        let rw_out = wait_disasm(&mut viewer);
        assert!(crate::desktop::tests::label(&rw_out, "mov rbp,rsp").is_some());
        let mut command = |cmd: &str| {
            writeln!(stdin, "{cmd}").unwrap();
            stdin.flush().unwrap();
            lines.next().unwrap().unwrap()
        };
        assert_eq!(command("CHANGE"), "OK");
        click_label(&mut viewer, "NOP instruction");
        assert_eq!(command("BYTES"), "C3 90 C3");
        assert!(!viewer.wrote && viewer.disasm.reselect);
        wait_disasm(&mut viewer);
        click_label(&mut viewer, "NOP instruction");
        assert_eq!(command("BYTES"), "C3 90 C3");
        assert_eq!(command("INVALID"), "OK");
        click_label(&mut viewer, "Refresh");
        wait_disasm(&mut viewer);
        assert!(viewer.disasm.reselect);
        click_label(&mut viewer, &format!("{rw_addr:016X}"));
        assert!(!viewer.disasm.reselect);
        click_label(&mut viewer, "NOP instruction");
        assert_eq!(command("BYTES"), "06 90 C3");
        assert!(!viewer.wrote);
        assert_eq!(command("RESTORE"), "OK");
        click_label(&mut viewer, "Refresh");
        wait_disasm(&mut viewer);
        assert!(viewer.disasm.reselect);
        click_label(&mut viewer, &format!("{rw_addr:016X}"));
        assert!(!viewer.disasm.reselect);
        click_label(&mut viewer, "NOP instruction");
        assert!(viewer.error.is_none(), "{:?}", viewer.error);
        assert!(viewer.wrote);
        let after_out = wait_disasm(&mut viewer);
        assert!(crate::desktop::tests::label(&after_out, "nop").is_some());
        assert_eq!(command("BYTES"), "90 90 90");

        // Restore 3-byte `mov rbp,rsp`, test inline Assemble:
        // 1) Oversize replacement (`mov eax, #999`, 5 bytes > 3 bytes) is rejected cleanly.
        assert_eq!(command("RESTORE"), "OK");
        click_label(&mut viewer, "Refresh");
        wait_disasm(&mut viewer);
        assert!(viewer.disasm.reselect);
        click_label(&mut viewer, &format!("{rw_addr:016X}"));
        assert!(!viewer.disasm.reselect);
        viewer.disasm.assemble_input = "ret".into();
        click_label(&mut viewer, &format!("{:016X}", rw_addr + 3));
        assert_eq!(viewer.selected, Some(rw_addr + 3));
        assert!(viewer.disasm.assemble_input.is_empty());
        viewer.disasm.assemble_input = "ret".into();
        viewer.follow_target(fn_addr);
        assert!(viewer.disasm.assemble_input.is_empty());
        wait_disasm(&mut viewer);
        viewer.disasm.assemble_input = "nop".into();
        click_label(&mut viewer, "Back");
        assert!(viewer.disasm.assemble_input.is_empty());
        wait_disasm(&mut viewer);
        assert_eq!(viewer.selected, Some(rw_addr));
        viewer.disasm.assemble_input = "mov eax, #999".into();
        click_label(&mut viewer, "Assemble");
        assert!(
            viewer
                .error
                .as_deref()
                .is_some_and(|e| e.contains("longer than")),
            "expected oversize assemble error, got {:?}",
            viewer.error
        );
        assert_eq!(command("BYTES"), "48 89 E5");

        // 2) Shorter replacement (`ret`, 1 byte < 3 bytes) is NOP-padded to `C3 90 90` and refreshed!
        viewer.disasm.assemble_input = "ret".into();
        click_label(&mut viewer, "Assemble");
        assert!(viewer.error.is_none(), "{:?}", viewer.error);
        assert!(viewer.disasm.assemble_input.is_empty());
        let asm_out = wait_disasm(&mut viewer);
        assert!(crate::desktop::tests::label(&asm_out, "ret").is_some());
        assert_eq!(command("BYTES"), "C3 90 90");

        viewer.edit(rw_addr, Kind::I32);
        assert_eq!(viewer.mode, Mode::Hex);
        assert!(viewer.focus_value);
        for _ in 0..200 {
            let out = run_frame(&mut viewer, vec![]);
            if crate::desktop::tests::label(&out, "Write value").is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!viewer.focus_value);
        assert!(ctx.memory(|m| m.focused().is_some()));
        assert_eq!(viewer.selected, Some(rw_addr));
        writeln!(stdin, "QUIT").unwrap();
        stdin.flush().unwrap();
        assert_eq!(lines.next().unwrap().unwrap(), "OK");
        assert!(child.wait().unwrap().success());
    }

    #[test]
    #[cfg(feature = "dom6")]
    #[ignore = "Requires DOM6_PID. Browse the four resource locations for a single human player."]
    fn live_memory_viewer() {
        let pid = std::env::var("DOM6_PID").unwrap().parse::<u32>().unwrap();
        let game = Game::running()
            .unwrap()
            .into_iter()
            .find(|g| g.pid == pid)
            .unwrap();
        let monitor = game.connect().unwrap();
        let players = monitor.sample().unwrap();
        assert_eq!(players.len(), 1);
        let player = &players[0];
        let process = Process::list()
            .unwrap()
            .into_iter()
            .find(|p| game.same_process(p))
            .unwrap();
        let session = std::sync::Arc::new(process.attach().unwrap());
        let ctx = Context::default();
        crate::desktop::style(&ctx);
        let mut viewer = Viewer::default();
        for (symbol, value) in [
            "dp6_nation",
            "dp6_nation+F04",
            "dp6_nation+F08",
            "dp6_nation+F24",
        ]
        .into_iter()
        .zip(player.values)
        {
            let at = monitor.resource_location(player, symbol).unwrap();
            viewer.browse(at, Kind::I32);
            for _ in 0..100 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(760., 480.),
                    )),
                    ..Default::default()
                };
                ctx.run_ui(input, |_| {
                    assert!(viewer.draw(&ctx, &session).is_none());
                })
                .textures_delta
                .clear();
                if viewer
                    .page
                    .as_ref()
                    .is_some_and(|p| p.start() == viewer.start)
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let page = viewer.page.as_ref().unwrap();
            assert_eq!(page.preview(at, Kind::I32), Some((value.to_string(), 4)));
            for (i, byte) in value.to_le_bytes().iter().enumerate() {
                assert_eq!(page.byte(at + i as u64), Some(*byte));
            }
            println!("{symbol} = {value}");
        }
    }
}
