//! Floating memory viewer owned by a single scanner session.
use crate::desktop::i18n::tr;
use crate::desktop::{ACCENT, INK, MUTED, SURFACE, TEXT, kind_picker, primary};
use anyhow::{Result, ensure};
use cheat_star::{
    Address, Record,
    scan::{
        Kind, Session,
        memory::{MemoryPage, ROW_BYTES, VIEW_BYTES},
    },
};
use eframe::egui::{self, Align2, Color32, Context, FontId, Key, RichText, Sense, Ui, pos2, vec2};
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_secs(1);
const STEP: u64 = VIEW_BYTES as u64;
const LAST_PAGE: u64 = (u64::MAX - STEP) & !0xf;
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

#[derive(Default)]
pub struct Viewer {
    open: bool,
    paused: bool,
    input: String,
    selected: Option<u64>,
    kind: Kind,
    start: u64,
    pending: super::sampling::Pending<MemoryPage>,
    page: Option<MemoryPage>,
    previous: Option<MemoryPage>,
    last: Option<Instant>,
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
    }

    pub fn browse(&mut self, at: u64, kind: Kind) {
        self.open();
        self.kind = kind;
        self.jump(at);
    }

    fn jump(&mut self, at: u64) {
        if at >= LAST_PAGE + STEP {
            self.error = Some(tr("Address too high to display a full row").into());
            return;
        }
        let start = (at & !0xf)
            .saturating_sub(3 * ROW_BYTES as u64)
            .min(LAST_PAGE);
        self.move_page(start, at);
    }

    fn move_page(&mut self, start: u64, at: u64) {
        self.pending.invalidate();
        self.start = start;
        self.selected = Some(at);
        self.input = format!("{at:X}");
        self.error = None;
        self.previous = None;
        self.last = None;
    }

    fn navigate(&mut self, forward: bool) {
        if let Some(at) = self.selected {
            let start = if forward {
                self.start.saturating_add(STEP).min(LAST_PAGE)
            } else {
                self.start.saturating_sub(STEP)
            };
            self.move_page(start, start + (at - self.start));
        }
    }

    fn refresh(&mut self, ctx: &Context, session: &std::sync::Arc<Session>) {
        if self.selected.is_none() {
            return;
        }
        if self
            .last
            .is_none_or(|t| !self.paused && t.elapsed() >= INTERVAL)
        {
            let Some(result) = self.pending.poll(ctx, || {
                let session = session.clone();
                let start = self.start;
                move || session.memory_page(start)
            }) else {
                return;
            };
            match result {
                Ok(page) => {
                    if self.page.is_none() {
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
            }
            ui.label(format!("{} · PID {}", p.name, p.pid));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(tr("Refresh")).clicked() {
                    self.last = None;
                }
                let mut auto = !self.paused;
                if ui.checkbox(&mut auto, "Auto · 1 s").changed() {
                    self.paused = !auto;
                }
                ui.colored_label(CHANGED, tr("Changed"));
                ui.colored_label(MUTED, tr("??  Unavailable"));
            });
        });
        ui.horizontal(|ui| {
            ui.label(tr("Address"));
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.input)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(157.)
                    .hint_text(tr("Hex address")),
            );
            if primary(ui, tr("Go")).clicked()
                || (field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
            {
                match Address::parse(&self.input, Kind::U8, 1) {
                    Ok(addr) => self.jump(addr.location),
                    Err(err) => self.error = Some(crate::desktop::i18n::engine(&err)),
                }
            }
            if ui
                .add_enabled(self.start > 0, egui::Button::new(tr("Previous page")))
                .clicked()
            {
                self.navigate(false);
            }
            if ui
                .add_enabled(
                    self.selected.is_some() && self.start < LAST_PAGE,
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
        let (Some(page), Some(at)) = (&self.page, self.selected) else {
            if self.error.is_none() {
                ui.label(tr("Enter a hexadecimal address or right-click a scan result or table row and choose Browse memory."));
            }
            return None;
        };
        if page.start() != self.start {
            // Keep the last grid visible with its own address labels, but
            // never preview or add a selection against the wrong bytes.
            grid(ui, page, None, at, 0);
            ui.spinner();
            return None;
        }
        let width = page.preview(at, self.kind).map_or(1, |(_, n)| n);
        let at = if let Some(clicked) = grid(ui, page, self.previous.as_ref(), at, width) {
            self.selected = Some(clicked);
            self.input = format!("{clicked:X}");
            self.error = None;
            ui.ctx().request_repaint();
            clicked
        } else {
            at
        };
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
                .add_sized([210., 26.], button)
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
                    egui::Button::new(tr("Add to table")),
                )
                .on_hover_text(tr(
                    "Add this absolute address and type to the current table",
                ))
                .clicked()
                && let Some((_, bytes)) = preview
            {
                add = Some(Record {
                    description: String::new(),
                    address: Address {
                        location: at,
                        kind: self.kind,
                        bytes,
                    },
                });
            }
        });
        let selected_byte = page.byte(at);
        if session.is_writable()
            && let Some(byte) = selected_byte
        {
            if self.edit_at != Some(at) || self.edit_kind != self.kind {
                self.edit_at = Some(at);
                self.edit_kind = self.kind;
                self.edit_byte = format!("{byte:02X}");
                self.edit_value = preview_text.unwrap_or_default();
            }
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
                let byte_enter = byte_field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if ui.button(tr("Write byte")).clicked() || byte_enter {
                    match parse_hex_byte(&self.edit_byte)
                        .and_then(|val| session.write_bytes(at, &[val]))
                    {
                        Ok(()) => {
                            self.error = None;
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
                let val_enter = val_field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if ui.button(tr("Write value")).clicked() || val_enter {
                    match session.write_value(at, self.kind, &self.edit_value) {
                        Ok(_) => {
                            self.error = None;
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
            ui.colored_label(MUTED, hint);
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
            .default_pos(ctx.content_rect().center() - vec2(349., 226.))
            .fade_in(false)
            .fade_out(false)
            .frame(egui::Frame::window(&ctx.global_style()).fill(SURFACE))
            .resizable(false)
            .collapsible(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width(680.);
                ui.spacing_mut().item_spacing = vec2(6., 5.);
                ui.spacing_mut().button_padding = vec2(8., 4.);
                self.toolbar(ui, session);
                if ui.ui_contains_pointer()
                    && let Some(at) = self.selected
                {
                    let scroll = ui.input(|i| {
                        i.events
                            .iter()
                            .filter_map(|event| match event {
                                egui::Event::MouseWheel { delta, .. } => Some(delta.y),
                                _ => None,
                            })
                            .sum::<f32>()
                    });
                    if scroll != 0. {
                        let shift = if scroll > 0. {
                            -(ROW_BYTES as i64)
                        } else {
                            ROW_BYTES as i64
                        };
                        let start = self.start.saturating_add_signed(shift).min(LAST_PAGE);
                        self.move_page(start, start + (at - self.start));
                    }
                }
                self.refresh(ctx, session);
                add = self.contents(ui, session);
                if let Some(err) = &self.error {
                    ui.colored_label(Color32::LIGHT_RED, err);
                }
            });
        if !open || add.is_some() {
            self.pending.invalidate();
            self.open = false;
            self.page = None;
            self.previous = None;
            self.error = None;
            self.edit_at = None;
            self.edit_byte.clear();
            self.edit_value.clear();
            self.focus_edit = false;
        }
        add
    }
}

fn grid(
    ui: &mut Ui,
    page: &MemoryPage,
    old: Option<&MemoryPage>,
    at: u64,
    width: usize,
) -> Option<u64> {
    const ROWS: usize = VIEW_BYTES / ROW_BYTES;
    const H: f32 = 19.;
    const CELL: f32 = 23.;
    const ASCII: f32 = 9.;
    let (area, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), H * (ROWS + 1) as f32),
        if width == 0 {
            Sense::hover()
        } else {
            Sense::click()
        },
    );
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 4., INK);
    let cell = |row: usize, col: usize, ascii: bool| {
        let (x, w) = if ascii {
            (526. + col as f32 * ASCII, ASCII)
        } else {
            (
                136. + col as f32 * CELL + if col >= 8 { 8. } else { 0. },
                CELL,
            )
        };
        egui::Rect::from_min_size(area.min + vec2(x, row as f32 * H), vec2(w, H))
    };
    let text = |p, s: String, color| {
        painter.text(p, Align2::CENTER_CENTER, s, FontId::monospace(13.), color);
    };
    text(
        pos2(area.left() + 68., area.top() + H / 2.),
        tr("Address").into(),
        MUTED,
    );
    text(
        pos2(area.left() + 598., area.top() + H / 2.),
        "ASCII".into(),
        MUTED,
    );
    for col in 0..ROW_BYTES {
        text(cell(0, col, false).center(), format!("{col:02X}"), MUTED);
    }
    let mut clicked = None;
    for row in 0..ROWS {
        let base = page.start() + (row * ROW_BYTES) as u64;
        let y = area.top() + H * (row + 1) as f32;
        if row % 2 == 0 {
            painter.rect_filled(
                egui::Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), H)),
                0.,
                SURFACE,
            );
        }
        text(
            pos2(area.left() + 68., y + H / 2.),
            format!("{base:016X}"),
            MUTED,
        );
        for col in 0..ROW_BYTES {
            let address = base + col as u64;
            let hex = cell(row + 1, col, false);
            let ascii = cell(row + 1, col, true);
            let selected = address.checked_sub(at).is_some_and(|n| n < width as u64);
            let hovered = width > 0
                && response
                    .hover_pos()
                    .is_some_and(|pos| hex.contains(pos) || ascii.contains(pos));
            if hovered && response.clicked() {
                clicked = Some(address);
            }
            if hovered || selected {
                let fill = if at == address {
                    ACCENT
                } else {
                    Color32::from_rgb(38, 84, 89)
                };
                painter.rect_filled(hex, 2., fill);
                painter.rect_filled(ascii, 1., fill);
            }
            let byte = page.byte(address);
            let changed = old.is_some_and(|p| page.changed_since(p, address));
            let color = if at == address {
                INK
            } else if changed {
                CHANGED
            } else if byte.is_none() {
                MUTED
            } else {
                TEXT
            };
            if changed {
                painter.line_segment([hex.left_bottom(), hex.right_bottom()], (2., CHANGED));
            }
            let character = match byte {
                Some(b @ 32..=126) => char::from(b),
                Some(_) => '.',
                None => '?',
            };
            text(
                hex.center(),
                byte.map_or_else(|| "??".into(), |b| format!("{b:02X}")),
                color,
            );
            text(ascii.center(), character.to_string(), color);
        }
    }
    clicked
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
    fn navigation_at_address_space_edges_never_wraps() {
        let mut viewer = Viewer::default();
        for at in [1, 0x1234, LAST_PAGE + STEP - 1] {
            viewer.browse(at, Kind::U8);
            for forward in [true, true, false, false] {
                viewer.navigate(forward);
                assert!((viewer.start..viewer.start + STEP).contains(&viewer.selected.unwrap()));
            }
        }
        let previous = viewer.selected;
        viewer.jump(u64::MAX);
        assert!(viewer.error.is_some());
        assert_eq!(viewer.selected, previous);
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
