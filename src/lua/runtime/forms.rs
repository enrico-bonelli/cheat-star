//! Windows created by table Lua, shared between the VM and a frontend.
//!
//! The VM publishes a snapshot of its visible forms after each command. The
//! frontend draws it and posts what the user did. Neither waits for the other.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering::SeqCst},
    },
};

const MAX_EVENTS: usize = 1024;
const MAX_DEPTH: usize = 40;
/// Cap total cloned UTF-8 bytes per published snapshot so shared Lua strings
/// cannot amplify memory past the VM's 64 MiB limit on the Rust heap.
pub(super) const MAX_SNAPSHOT_BYTES: usize = 4 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 256 * 1024;

/// What a control looks like and how it reacts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ControlKind {
    Button,
    CheckBox,
    ComboBox,
    Edit,
    Form,
    GroupBox,
    Label,
    ListBox,
    Memo,
    #[default]
    Panel,
    ProgressBar,
    TrackBar,
}

/// One form or control. Coordinates are pixels relative to its parent, and
/// colors are `0xRRGGBB`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Control {
    pub id: u64,
    pub kind: ControlKind,
    pub text: String,
    pub rect: [f32; 4],
    pub color: Option<u32>,
    pub font_color: Option<u32>,
    /// In points, as in the script.
    pub font_size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub enabled: bool,
    pub wrap: bool,
    pub read_only: bool,
    pub password: bool,
    pub centered: bool,
    pub border: bool,
    pub clickable: bool,
    /// The script wants to know when the pointer enters or leaves.
    pub hover: bool,
    pub checked: bool,
    pub range: [f64; 2],
    pub position: f64,
    pub items: Vec<String>,
    pub selected: Option<usize>,
    pub children: Vec<Control>,
    // Only for forms.
    pub resizable: bool,
    pub on_top: bool,
    pub minimized: bool,
    pub placed: Option<[f32; 2]>,
    /// Changes when the script, not the user, sets the size.
    pub size_revision: u64,
    /// Changes when the script asks to bring the form to the front.
    pub raised: u64,
}

/// What the user did to a control.
#[derive(Clone, Debug, PartialEq)]
pub enum FormAction {
    Click,
    Text(String),
    Check(bool),
    Select(usize),
    Slide(f64),
    Enter,
    Leave,
    Resize(f32, f32),
    Close,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FormEvent {
    pub id: u64,
    pub action: FormAction,
}

type Notify = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct State {
    forms: Arc<Vec<Control>>,
    events: VecDeque<FormEvent>,
    worker: Option<Notify>,
    frontend: Option<Notify>,
}

/// Meeting point of one Lua VM and the frontend that shows its forms.
#[derive(Default)]
pub struct FormHost {
    state: Mutex<State>,
    version: AtomicU64,
}

impl FormHost {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The forms that should be on screen.
    pub fn forms(&self) -> Arc<Vec<Control>> {
        Arc::clone(&self.lock().forms)
    }

    /// Increases with every published change.
    pub fn version(&self) -> u64 {
        self.version.load(SeqCst)
    }

    /// Call `notify` whenever the forms change.
    pub fn on_change(&self, notify: impl Fn() + Send + Sync + 'static) {
        self.lock().frontend = Some(Arc::new(notify));
    }

    /// Queue what the user did and wake the VM.
    pub fn post(&self, id: u64, action: FormAction) {
        let mut state = self.lock();
        // Only the latest of these matters while the VM is busy.
        if let Some(last) = state.events.back_mut()
            && last.id == id
            && matches!(
                (&last.action, &action),
                (FormAction::Text(_), FormAction::Text(_))
                    | (FormAction::Slide(_), FormAction::Slide(_))
                    | (FormAction::Resize(..), FormAction::Resize(..))
            )
        {
            last.action = action;
        } else if state.events.len() < MAX_EVENTS {
            state.events.push_back(FormEvent { id, action });
        }
        let worker = state.worker.clone();
        drop(state);
        if let Some(notify) = worker {
            notify();
        }
    }

    pub(super) fn attach(&self, worker: impl Fn() + Send + Sync + 'static) {
        self.lock().worker = Some(Arc::new(worker));
    }

    /// The VM is gone, and its forms with it.
    pub(super) fn close(&self) {
        let mut state = self.lock();
        state.worker = None;
        state.events.clear();
        drop(state);
        if !self.forms().is_empty() {
            self.publish(Vec::new());
        }
    }

    pub(super) fn take_events(&self) -> VecDeque<FormEvent> {
        std::mem::take(&mut self.lock().events)
    }

    pub(super) fn publish(&self, forms: Vec<Control>) {
        let mut state = self.lock();
        if *state.forms == forms {
            return;
        }
        state.forms = Arc::new(forms);
        self.version.fetch_add(1, SeqCst);
        let frontend = state.frontend.clone();
        drop(state);
        if let Some(notify) = frontend {
            notify();
        }
    }
}

/// Lua numbers can be infinite or absurd. Keep layouts finite and ignore
/// accidental non-numeric assignments (e.g. `trackbar.Position = ""`).
fn number(table: &mlua::Table, key: &str) -> mlua::Result<f64> {
    let value = match table.raw_get::<mlua::Value>(key)? {
        mlua::Value::Number(v) => Some(v),
        mlua::Value::Integer(v) => Some(v as f64),
        mlua::Value::String(s) => s.to_str().ok().and_then(|t| t.trim().parse::<f64>().ok()),
        _ => None,
    };
    Ok(value
        .filter(|v| v.is_finite())
        .unwrap_or(0.)
        .clamp(-1e9, 1e9))
}

fn pixels(table: &mlua::Table, key: &str) -> mlua::Result<f32> {
    Ok(number(table, key)?.clamp(-20_000., 20_000.) as f32)
}

/// Delphi colors are `0xBBGGRR`. Larger values name system colors.
fn color(table: &mlua::Table, key: &str) -> mlua::Result<Option<u32>> {
    Ok(match table.raw_get::<mlua::Value>(key)? {
        mlua::Value::Integer(v @ 0..=0xFF_FFFF) => {
            let v = v as u32;
            Some((v & 0xFF) << 16 | v & 0xFF00 | v >> 16)
        }
        _ => None,
    })
}

fn bounded_string(s: &mlua::String, budget: &mut usize) -> mlua::Result<String> {
    let raw = s.as_bytes();
    let take = raw.len().min(MAX_TEXT_BYTES);
    if take > *budget {
        return Err(mlua::Error::runtime("Window text size limit exceeded"));
    }
    *budget -= take;
    Ok(String::from_utf8_lossy(&raw[..take]).into_owned())
}

fn text(table: &mlua::Table, key: &str, budget: &mut usize) -> mlua::Result<String> {
    match table.raw_get::<Option<mlua::String>>(key)? {
        Some(s) => bounded_string(&s, budget),
        None => Ok(String::new()),
    }
}

pub(super) fn control(
    table: &mlua::Table,
    depth: usize,
    budget: &mut usize,
) -> mlua::Result<Control> {
    if depth > MAX_DEPTH {
        return Err(mlua::Error::runtime("Component depth limit exceeded"));
    }
    let flag = |key: &str| table.raw_get::<Option<bool>>(key).map(|v| v == Some(true));
    let kind = match table
        .raw_get::<Option<mlua::String>>("kind")?
        .map(|s| s.to_string_lossy())
        .as_deref()
    {
        Some("Button") => ControlKind::Button,
        Some("CheckBox") => ControlKind::CheckBox,
        Some("ComboBox") => ControlKind::ComboBox,
        Some("Edit") => ControlKind::Edit,
        Some("Form") => ControlKind::Form,
        Some("GroupBox") => ControlKind::GroupBox,
        Some("Label") => ControlKind::Label,
        Some("ListBox") => ControlKind::ListBox,
        Some("Memo") => ControlKind::Memo,
        Some("ProgressBar") => ControlKind::ProgressBar,
        Some("TrackBar") => ControlKind::TrackBar,
        _ => ControlKind::Panel,
    };
    let list = |key: &str| table.raw_get::<Option<mlua::Table>>(key);
    let mut children = Vec::new();
    if let Some(rows) = list("children")? {
        for child in rows.sequence_values::<mlua::Table>() {
            children.push(control(&child?, depth + 1, budget)?);
        }
    }
    let mut items = Vec::new();
    if let Some(rows) = list("items")? {
        for item in rows.sequence_values::<mlua::String>() {
            items.push(bounded_string(&item?, budget)?);
        }
    }
    Ok(Control {
        id: table.raw_get("id")?,
        kind,
        text: text(table, "text", budget)?,
        rect: [
            pixels(table, "x")?,
            pixels(table, "y")?,
            pixels(table, "w")?.max(0.),
            pixels(table, "h")?.max(0.),
        ],
        color: color(table, "color")?,
        font_color: color(table, "fontColor")?,
        font_size: pixels(table, "fontSize")?.abs().clamp(4., 96.),
        bold: flag("bold")?,
        italic: flag("italic")?,
        underline: flag("underline")?,
        enabled: flag("enabled")?,
        wrap: flag("wrap")?,
        read_only: flag("readOnly")?,
        password: flag("password")?,
        centered: flag("centered")?,
        border: flag("border")?,
        clickable: flag("clickable")?,
        hover: flag("hover")?,
        checked: flag("checked")?,
        range: [number(table, "min")?, number(table, "max")?],
        position: number(table, "position")?,
        items,
        selected: table
            .raw_get::<Option<i64>>("selected")?
            .and_then(|i| usize::try_from(i).ok()),
        children,
        resizable: flag("resizable")?,
        on_top: flag("onTop")?,
        minimized: flag("minimized")?,
        placed: if flag("placed")? {
            Some([pixels(table, "x")?, pixels(table, "y")?])
        } else {
            None
        },
        size_revision: table.raw_get::<Option<u64>>("sizeRevision")?.unwrap_or(0),
        raised: table.raw_get::<Option<u64>>("raised")?.unwrap_or(0),
    })
}

/// The events as the Lua side reads them: `{id=, name=, value=, extra=}`.
pub(super) fn events(lua: &mlua::Lua, host: &FormHost) -> mlua::Result<mlua::Table> {
    let list = lua.create_table()?;
    for event in host.take_events() {
        let row = lua.create_table()?;
        row.raw_set("id", event.id)?;
        let name = match event.action {
            FormAction::Click => "click",
            FormAction::Text(text) => {
                row.raw_set("value", text)?;
                "text"
            }
            FormAction::Check(on) => {
                row.raw_set("value", on)?;
                "check"
            }
            FormAction::Select(index) => {
                row.raw_set("value", index)?;
                "select"
            }
            FormAction::Slide(position) => {
                row.raw_set("value", position.round() as i64)?;
                "slide"
            }
            FormAction::Enter => "enter",
            FormAction::Leave => "leave",
            FormAction::Resize(width, height) => {
                row.raw_set("value", width.round() as i64)?;
                row.raw_set("extra", height.round() as i64)?;
                "resize"
            }
            FormAction::Close => "close",
        };
        row.raw_set("name", name)?;
        list.raw_push(row)?;
    }
    Ok(list)
}
