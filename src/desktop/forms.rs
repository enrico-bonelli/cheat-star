//! Windows created by table Lua, each in a native window of its own.

use cheat_star::lua::{Control, ControlKind, FormAction, FormHost};
use eframe::egui::{
    self, Align, Button, Checkbox, Color32, Context, FontId, Id, Layout, Pos2, ProgressBar, Rect,
    Response, RichText, ScrollArea, Sense, Slider, Stroke, StrokeKind, TextEdit, Ui, UiBuilder,
    Vec2, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId, WindowLevel, pos2, vec2,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Windows lays out fonts in points at 96 DPI.
const PIXELS_PER_POINT: f32 = 96. / 72.;
/// Space a group box needs for its caption.
const GROUP_CAPTION: f32 = 16.;
/// How long a window may take to accept a size chosen by the script.
const RESIZE_GRACE: Duration = Duration::from_millis(500);

fn viewport(form: u64) -> ViewportId {
    ViewportId::from_hash_of(("lua-form", form))
}

fn rgb(color: u32) -> Color32 {
    let [_, r, g, b] = color.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

/// `&File` underlines a letter in Windows. `&&` is a real ampersand.
fn caption(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '&' {
            out.push(c);
        } else if let Some(next) = chars.next() {
            out.push(next);
        }
    }
    out
}

/// What the user typed, which may be ahead of what the script has seen.
#[derive(Default)]
struct Typed {
    text: String,
    shown: String,
    sent: VecDeque<String>,
}

impl Typed {
    fn normal(text: &str) -> String {
        let text = text.replace("\r\n", "\n");
        text.trim_end_matches('\n').to_owned()
    }

    fn sync(&mut self, script: &str) {
        let script = Self::normal(script);
        if script == self.shown {
            return;
        }
        if let Some(at) = self.sent.iter().position(|text| *text == script) {
            // An echo of earlier typing. Newer characters stay.
            self.sent.drain(..=at);
        } else {
            self.sent.clear();
            self.text.clone_from(&script);
        }
        self.shown = script;
    }
}

struct Window {
    host: Arc<FormHost>,
    typed: BTreeMap<u64, Typed>,
    hovered: BTreeSet<u64>,
    revision: Option<u64>,
    raised: u64,
    minimized: bool,
    /// Size asked from the window manager.
    size: Vec2,
    /// Size the script knows.
    known: Vec2,
    settle: Option<Instant>,
    position: Option<Pos2>,
}

impl Window {
    fn new(host: Arc<FormHost>, form: &Control, monitor: Option<Vec2>) -> Self {
        let size = vec2(form.rect[2], form.rect[3]).max(Vec2::splat(16.));
        Self {
            host,
            typed: BTreeMap::new(),
            hovered: BTreeSet::new(),
            revision: None,
            raised: form.raised,
            minimized: false,
            size,
            known: size,
            settle: None,
            position: monitor.map(|m| ((m - size) / 2.).max(Vec2::ZERO).to_pos2()),
        }
    }

    fn builder(&mut self, form: &Control) -> ViewportBuilder {
        if self.revision != Some(form.size_revision) {
            self.revision = Some(form.size_revision);
            self.size = vec2(form.rect[2], form.rect[3]).max(Vec2::splat(16.));
            self.known = self.size;
            self.settle = Some(Instant::now() + RESIZE_GRACE);
        }
        if let Some([x, y]) = form.placed {
            self.position = Some(pos2(x, y));
        }
        let level = if form.on_top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        };
        let mut builder = ViewportBuilder::default()
            .with_title(form.text.clone())
            .with_inner_size(self.size)
            .with_resizable(form.resizable)
            .with_window_level(level);
        if let Some(position) = self.position {
            builder = builder.with_position(position);
        }
        builder
    }

    fn post(&self, id: u64, action: FormAction) {
        self.host.post(id, action);
    }

    fn show(&mut self, ui: &mut Ui, class: ViewportClass, form: &Control) {
        let native = class != ViewportClass::EmbeddedWindow;
        if native {
            if ui.input(|i| i.viewport().close_requested()) {
                self.post(form.id, FormAction::Close);
            }
            if self.raised != form.raised {
                self.raised = form.raised;
                ui.ctx().send_viewport_cmd(ViewportCommand::Focus);
            }
            if form.minimized != self.minimized {
                self.minimized = form.minimized;
                if form.minimized {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
                }
            }
        }
        let area = if native {
            ui.max_rect()
        } else {
            ui.set_min_size(self.size);
            Rect::from_min_size(ui.min_rect().min, self.size)
        };
        if native {
            let size = area.size().round();
            if (size - self.known).abs().max_elem() < 1. {
                self.settle = None;
            } else if self.settle.is_none_or(|limit| Instant::now() >= limit) {
                self.settle = None;
                self.size = size;
                self.known = size;
                self.post(form.id, FormAction::Resize(size.x, size.y));
            } else {
                ui.ctx().request_repaint_after(RESIZE_GRACE);
            }
        }
        let back = form.color.map(rgb);
        let fill = back.unwrap_or(ui.visuals().panel_fill);
        ui.painter().rect_filled(area, 0., fill);
        for child in &form.children {
            self.control(ui, area.min, area, child, fill);
        }
    }

    fn text_color(&self, ui: &Ui, control: &Control, back: Color32) -> Color32 {
        let color = control.font_color.map(rgb).unwrap_or_else(|| {
            // Scripts often set only the background.
            if back.intensity() > 0.5 {
                Color32::BLACK
            } else {
                ui.visuals().strong_text_color()
            }
        });
        if control.enabled {
            color
        } else {
            color.gamma_multiply(0.5)
        }
    }

    fn hover(&mut self, control: &Control, response: &Response) {
        if !control.hover {
            return;
        }
        let inside = response.contains_pointer();
        if inside && self.hovered.insert(control.id) {
            self.post(control.id, FormAction::Enter);
        } else if !inside && self.hovered.remove(&control.id) {
            self.post(control.id, FormAction::Leave);
        }
    }

    fn control(&mut self, ui: &mut Ui, origin: Pos2, clip: Rect, control: &Control, back: Color32) {
        let [x, y, w, h] = control.rect;
        let rect = Rect::from_min_size(origin + vec2(x, y), vec2(w, h));
        let visible = clip.intersect(rect);
        if !visible.is_positive() {
            return;
        }
        let id = Id::new(("lua-control", control.id));
        let builder = UiBuilder::new()
            .id(id)
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center));
        let mut area = ui.new_child(builder);
        area.set_clip_rect(clip.intersect(ui.clip_rect()));
        if !control.enabled {
            area.disable();
        }
        let ui = &mut area;
        let own = control.color.map(rgb);
        let color = self.text_color(ui, control, own.unwrap_or(back));
        let font = FontId::proportional(control.font_size * PIXELS_PER_POINT);
        let rich = |text: String| {
            let mut text = RichText::new(text).font(font.clone()).color(color);
            if control.italic {
                text = text.italics();
            }
            if control.underline {
                text = text.underline();
            }
            text
        };
        ui.spacing_mut().button_padding = vec2(2., 1.);

        let response = match control.kind {
            ControlKind::Button => {
                let mut button = Button::new(rich(caption(&control.text))).truncate();
                if let Some(own) = own {
                    button = button.fill(own);
                }
                let response = ui.add_sized(rect.size(), button);
                if response.clicked() {
                    self.post(control.id, FormAction::Click);
                }
                response
            }
            ControlKind::CheckBox => {
                let mut on = control.checked;
                let label = rich(caption(&control.text));
                let response = ui.add(Checkbox::new(&mut on, label));
                if response.changed() {
                    self.post(control.id, FormAction::Check(on));
                }
                response
            }
            ControlKind::Edit | ControlKind::Memo => {
                self.edit(ui, control, rect, &font, color, own)
            }
            ControlKind::ComboBox => {
                let mut picked = None;
                let shown = egui::ComboBox::from_id_salt("list")
                    .width(w - 2. * ui.spacing().button_padding.x)
                    .selected_text(RichText::new(&control.text).font(font.clone()))
                    .show_ui(ui, |ui| {
                        for (i, item) in control.items.iter().enumerate() {
                            let current = control.selected == Some(i);
                            if ui.selectable_label(current, item).clicked() {
                                picked = Some(i);
                            }
                        }
                    });
                if let Some(index) = picked {
                    self.post(control.id, FormAction::Select(index));
                }
                shown.response
            }
            ControlKind::ListBox => {
                let fill = own.unwrap_or(ui.visuals().extreme_bg_color);
                ui.painter().rect_filled(rect, 0., fill);
                let mut picked = None;
                let list = ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                        for (i, item) in control.items.iter().enumerate() {
                            let current = control.selected == Some(i);
                            if ui.selectable_label(current, rich(item.clone())).clicked() {
                                picked = Some(i);
                            }
                        }
                    })
                    .response
                });
                if let Some(index) = picked {
                    self.post(control.id, FormAction::Select(index));
                }
                list.inner
            }
            ControlKind::TrackBar => {
                let [min, max] = control.range;
                let mut position = control.position;
                ui.spacing_mut().slider_width = w;
                let slider = Slider::new(&mut position, min..=max.max(min))
                    .step_by(1.)
                    .show_value(false);
                let response = ui.add(slider);
                if response.changed() {
                    self.post(control.id, FormAction::Slide(position));
                }
                response
            }
            ControlKind::ProgressBar => {
                let [min, max] = control.range;
                let part = if max > min {
                    ((control.position - min) / (max - min)).clamp(0., 1.)
                } else {
                    0.
                };
                let bar = ProgressBar::new(part as f32)
                    .desired_height(h)
                    .corner_radius(2.);
                ui.add_sized(rect.size(), bar)
            }
            ControlKind::Label => {
                let text = caption(&control.text);
                let wrap = if control.wrap { w } else { f32::INFINITY };
                let galley = ui.painter().layout(text, font.clone(), color, wrap);
                let mut at = rect.min;
                if control.centered {
                    at.x += ((w - galley.size().x) / 2.).max(0.);
                }
                let area = Rect::from_min_size(at, galley.size()).union(rect);
                if let Some(own) = own {
                    ui.painter().rect_filled(rect, 0., own);
                }
                ui.painter().galley(at, galley.clone(), color);
                if control.bold {
                    // There is no bold font. A second pass thickens the letters.
                    ui.painter()
                        .galley(at + vec2(0.6, 0.), galley.clone(), color);
                }
                if control.underline {
                    let line = at.y + galley.size().y - 1.;
                    let stroke = Stroke::new(1., color);
                    let across = at.x..=at.x + galley.size().x;
                    ui.painter().hline(across, line, stroke);
                }
                self.surface(ui, id, control, area)
            }
            ControlKind::GroupBox | ControlKind::Panel | ControlKind::Form => {
                if let Some(own) = own {
                    ui.painter().rect_filled(rect, 0., own);
                }
                let group = control.kind == ControlKind::GroupBox;
                let frame = if group {
                    rect.with_min_y(rect.min.y + GROUP_CAPTION / 2.)
                } else {
                    rect
                };
                if control.border {
                    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
                    let inside = StrokeKind::Inside;
                    ui.painter().rect_stroke(frame, 0., stroke, inside);
                }
                if !control.text.is_empty() {
                    let text = caption(&control.text);
                    let galley = ui.painter().layout_no_wrap(text, font.clone(), color);
                    let at = if group {
                        rect.min + vec2(8., 0.)
                    } else if control.centered {
                        rect.center() - galley.size() / 2.
                    } else {
                        rect.left_center() + vec2(2., -galley.size().y / 2.)
                    };
                    if group {
                        let behind = Rect::from_min_size(at, galley.size()).expand2(vec2(3., 0.));
                        ui.painter().rect_filled(behind, 0., own.unwrap_or(back));
                    }
                    ui.painter().galley(at, galley, color);
                }
                self.surface(ui, id, control, visible)
            }
        };
        self.hover(control, &response);

        let shift = match control.kind {
            ControlKind::GroupBox => vec2(0., GROUP_CAPTION),
            _ => Vec2::ZERO,
        };
        for child in &control.children {
            self.control(ui, rect.min + shift, visible, child, own.unwrap_or(back));
        }
    }

    /// Labels and panels only react where the script asked for it, so that
    /// they do not hide what is behind them.
    fn surface(&self, ui: &Ui, id: Id, control: &Control, rect: Rect) -> Response {
        let sense = if control.clickable && control.enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let response = ui.interact(rect.intersect(ui.clip_rect()), id.with("surface"), sense);
        if response.clicked() {
            self.post(control.id, FormAction::Click);
        }
        response
    }

    fn edit(
        &mut self,
        ui: &mut Ui,
        control: &Control,
        rect: Rect,
        font: &FontId,
        color: Color32,
        own: Option<Color32>,
    ) -> Response {
        let fill = own.unwrap_or(ui.visuals().extreme_bg_color);
        let color = match control.font_color {
            None if own.is_none() => ui.visuals().text_color(),
            _ => color,
        };
        let typed = self.typed.entry(control.id).or_default();
        typed.sync(&control.text);
        let memo = control.kind == ControlKind::Memo;
        let edit = if memo {
            TextEdit::multiline(&mut typed.text)
        } else {
            TextEdit::singleline(&mut typed.text).password(control.password)
        };
        let edit = edit
            .id(Id::new(("lua-edit", control.id)))
            .font(font.clone())
            .text_color(color)
            .background_color(fill)
            .interactive(!control.read_only && control.enabled)
            .desired_width(rect.width());
        let response = if memo {
            ui.painter().rect_filled(rect, 0., fill);
            let area = ScrollArea::both().auto_shrink(false);
            area.show(ui, |ui| ui.add(edit)).inner
        } else {
            ui.add_sized(rect.size(), edit)
        };
        if response.changed() {
            let text = typed.text.clone();
            typed.sent.push_back(Typed::normal(&text));
            self.post(control.id, FormAction::Text(text));
        }
        response
    }
}

/// The windows of the current table.
#[derive(Default)]
pub(super) struct Windows {
    host: Option<Arc<FormHost>>,
    open: BTreeMap<u64, Arc<Mutex<Window>>>,
}

impl Windows {
    /// Show the forms of `host`. Call this in every pass of the main window.
    pub(super) fn draw(&mut self, ctx: &Context, host: Option<&Arc<FormHost>>) {
        let same = match (&self.host, host) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => return,
            _ => false,
        };
        if !same {
            self.open.clear();
            self.host = host.cloned();
            if let Some(host) = host {
                let source = Arc::downgrade(host);
                let ctx = ctx.clone();
                host.on_change(move || {
                    ctx.request_repaint_of(ViewportId::ROOT);
                    if let Some(host) = source.upgrade() {
                        for form in host.forms().iter() {
                            ctx.request_repaint_of(viewport(form.id));
                        }
                    }
                });
            }
        }
        let Some(host) = host else { return };
        let forms = host.forms();
        self.open.retain(|id, _| forms.iter().any(|f| f.id == *id));
        for form in forms.iter() {
            let monitor = ctx.input(|i| i.viewport().monitor_size);
            let window = self.open.entry(form.id).or_insert_with(|| {
                let window = Window::new(Arc::clone(host), form, monitor);
                Arc::new(Mutex::new(window))
            });
            let builder = window
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .builder(form);
            let window = Arc::clone(window);
            let id = form.id;
            ctx.show_viewport_deferred(viewport(id), builder, move |ui, class| {
                let mut window = window.lock().unwrap_or_else(|e| e.into_inner());
                // Only this window may be repainted, so ask for the latest.
                let forms = window.host.forms();
                if let Some(form) = forms.iter().find(|f| f.id == id) {
                    window.show(ui, class, form);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_is_not_undone_by_a_slow_script() {
        let mut typed = Typed::default();
        for text in ["a", "ab"] {
            typed.text = text.into();
            typed.sent.push_back(text.into());
        }
        typed.sync("a");
        assert_eq!(typed.text, "ab");
        typed.sync("ab\r\n");
        assert_eq!(typed.text, "ab");
        typed.sync("changed by the script");
        assert_eq!(typed.text, "changed by the script");
    }

    #[test]
    fn captions_drop_shortcut_marks() {
        assert_eq!(caption("&Save && close"), "Save & close");
        assert_eq!(rgb(0x112233), Color32::from_rgb(0x11, 0x22, 0x33));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn script_windows_can_be_used_with_the_mouse() {
        use crate::desktop::tests::{click, frame, label};
        use crate::desktop::{App, Editor, style};
        use cheat_star::{
            Table,
            scan::{Launched, WritePolicy},
        };
        use std::process::{Command, Stdio};

        let mut cmd = Command::new("sleep");
        cmd.arg("30").stdin(Stdio::null()).stdout(Stdio::null());
        let launched = Launched::spawn(&mut cmd).unwrap();
        let session = launched.attach_writable_with_policy(WritePolicy::CodePatch);
        let xml = r#"<CheatTable><CheatEntries><CheatEntry><ID>1</ID>
<Description>"Window"</Description><VariableType>Auto Assembler Script</VariableType>
<AssemblerScript><![CDATA[[ENABLE]
luacall(openWindow())
[DISABLE]
luacall(form.destroy())
]]></AssemblerScript></CheatEntry></CheatEntries><LuaScript><![CDATA[
function openWindow()
  form = createForm(false)
  form.Caption, form.Width, form.Height, form.Color = 'Teleport', 300, 150, 0x1F1F1F
  local panel = createPanel(form)
  panel.Align, panel.Color = alClient, 0x202020
  local name = createLabel(panel)
  name.Left, name.Top, name.Caption = 10, 10, 'Nowhere'
  local go = createButton(panel)
  go.Left, go.Top, go.Width, go.Caption = 10, 40, 120, '&Go'
  go.OnClick = function() name.Caption = 'Arrived' end
  local tile = createPanel(panel)
  tile.Left, tile.Top, tile.Width, tile.Height, tile.Caption = 10, 80, 120, 30, 'Tile'
  tile.OnClick = function() name.Caption = 'Tile used' end
  form.show()
end
]]></LuaScript></CheatTable>"#;
        let ctx = Context::default();
        style(&ctx);
        let mut app = App::default();
        app.scanner.hidden = true;
        app.scanner.session = Some(Arc::new(session.unwrap()));
        app.doc = Some(Editor::new(Table::parse(xml.into()).unwrap(), None));
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Allow scripts");
        frame(&ctx, &mut app, vec![]);
        let toggle = |app: &mut App| {
            let doc = app.doc.as_mut().unwrap();
            doc.scripts.toggle(&ctx, &doc.table, 0).unwrap();
        };
        let wait = |app: &mut App, text: &str, shown: bool| {
            for _ in 0..600 {
                let output = frame(&ctx, app, vec![]);
                if label(&output, text).is_some() == shown {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let doc = app.doc.as_ref().unwrap();
            panic!(
                "{text} shown={shown} never happened: {:?}",
                doc.scripts.lua_log()
            );
        };
        toggle(&mut app);
        wait(&mut app, "Nowhere", true);
        click(&ctx, &mut app, "Go");
        wait(&mut app, "Arrived", true);
        click(&ctx, &mut app, "Tile");
        wait(&mut app, "Tile used", true);
        toggle(&mut app);
        wait(&mut app, "Tile used", false);
    }
}
