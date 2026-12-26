//! Global & in-app table hotkeys (100% safe Rust).
//!
//! Global capture backends (tried in order on explicit per-session opt-in):
//! 1. Linux `/dev/input/event*` keyboards (works on Wayland & X11 if readable).
//! 2. X11 `x11rb` passive `query_keymap` (works on X11 & XWayland).
//! 3. Focused-window `egui` key events (always available as fallback).
//!
//! Global chords execute directly on the background listener thread using
//! thread-safe `Arc<Session>` and `Arc<Freezer>`, and script toggles go through
//! [`Background`] with the same planner as the window, so hotkeys fire immediately even when the Cheat Star window is minimized or
//! covered by a fullscreen game, without queuing up delayed bursts. When Cheat
//! Star is focused and a text input (or the hotkey recorder) is active, global
//! chords are suppressed immediately.
use crate::desktop::i18n::tr;
use crate::desktop::{ACCENT, AMBER, Editor, INK, MUTED, scripts::Background};
use cheat_star::{
    Hotkey, Table,
    scan::{Freezer, Session, Watch},
};
use eframe::egui::{self, Color32, Context, Key, RichText, TextEdit};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const DEBOUNCE: Duration = Duration::from_millis(150);
const MAX_OUTCOMES: usize = 64;
/// How long typing in Cheat Star mutes hotkeys without a new frame. A window
/// hidden mid-edit draws no frames and would otherwise mute them for good.
const TYPING_TIMEOUT: Duration = Duration::from_millis(1500);
const TYPING_REFRESH: Duration = Duration::from_millis(400);

/// Set while the user types in Cheat Star itself. Expires unless renewed.
#[derive(Default)]
struct Typing(Mutex<Option<Instant>>);

impl Typing {
    fn set(&self, typing: bool) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = typing.then(Instant::now);
    }

    fn active(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some_and(|at| at.elapsed() < TYPING_TIMEOUT)
    }
}

/// Normalize left/right modifier VK codes to their generic CE counterparts.
pub fn normalize_vk(vk: u8) -> u8 {
    match vk {
        160 | 161 => 16, // LSHIFT / RSHIFT -> VK_SHIFT
        162 | 163 => 17, // LCONTROL / RCONTROL -> VK_CONTROL
        164 | 165 => 18, // LMENU / RMENU -> VK_MENU (Alt)
        92 => 91,        // RWIN -> LWIN
        other => other,
    }
}

pub fn vk_name(vk: u8) -> String {
    match normalize_vk(vk) {
        8 => "Backspace".into(),
        9 => "Tab".into(),
        13 => "Enter".into(),
        16 => "Shift".into(),
        17 => "Ctrl".into(),
        18 => "Alt".into(),
        19 => "Pause".into(),
        20 => "CapsLock".into(),
        27 => "Esc".into(),
        32 => "Space".into(),
        33 => "PageUp".into(),
        34 => "PageDown".into(),
        35 => "End".into(),
        36 => "Home".into(),
        37 => "Left".into(),
        38 => "Up".into(),
        39 => "Right".into(),
        40 => "Down".into(),
        45 => "Insert".into(),
        46 => "Delete".into(),
        48..=57 => (vk as char).to_string(),
        65..=90 => (vk as char).to_string(),
        91 => "Super".into(),
        96..=105 => format!("Numpad{}", vk - 96),
        106 => "Numpad*".into(),
        107 => "Numpad+".into(),
        109 => "Numpad-".into(),
        110 => "Numpad.".into(),
        111 => "Numpad/".into(),
        112..=135 => format!("F{}", vk - 111),
        144 => "NumLock".into(),
        145 => "ScrollLock".into(),
        186 => ";".into(),
        187 => "=".into(),
        188 => ",".into(),
        189 => "-".into(),
        190 => ".".into(),
        191 => "/".into(),
        192 => "`".into(),
        219 => "[".into(),
        220 => "\\".into(),
        221 => "]".into(),
        222 => "'".into(),
        other => format!("VK_{other}"),
    }
}

pub fn format_chord(keys: &[u8]) -> String {
    if keys.is_empty() {
        return tr("(none)").into();
    }
    let mut mods = Vec::new();
    let mut rest = Vec::new();
    for &k in keys {
        let n = normalize_vk(k);
        match n {
            17 | 18 | 16 | 91 => {
                if !mods.contains(&n) {
                    mods.push(n);
                }
            }
            _ => rest.push(n),
        }
    }
    mods.sort_by_key(|&m| match m {
        17 => 0,
        18 => 1,
        16 => 2,
        91 => 3,
        _ => 4,
    });
    mods.into_iter()
        .chain(rest)
        .map(vk_name)
        .collect::<Vec<_>>()
        .join("+")
}

pub fn egui_key_to_vk(key: Key) -> Option<u8> {
    Some(match key {
        Key::ArrowDown => 40,
        Key::ArrowLeft => 37,
        Key::ArrowRight => 39,
        Key::ArrowUp => 38,
        Key::Escape => 27,
        Key::Tab => 9,
        Key::Backspace => 8,
        Key::Enter => 13,
        Key::Space => 32,
        Key::Insert => 45,
        Key::Delete => 46,
        Key::Home => 36,
        Key::End => 35,
        Key::PageUp => 33,
        Key::PageDown => 34,
        Key::Num0 => 48,
        Key::Num1 => 49,
        Key::Num2 => 50,
        Key::Num3 => 51,
        Key::Num4 => 52,
        Key::Num5 => 53,
        Key::Num6 => 54,
        Key::Num7 => 55,
        Key::Num8 => 56,
        Key::Num9 => 57,
        Key::A => 65,
        Key::B => 66,
        Key::C => 67,
        Key::D => 68,
        Key::E => 69,
        Key::F => 70,
        Key::G => 71,
        Key::H => 72,
        Key::I => 73,
        Key::J => 74,
        Key::K => 75,
        Key::L => 76,
        Key::M => 77,
        Key::N => 78,
        Key::O => 79,
        Key::P => 80,
        Key::Q => 81,
        Key::R => 82,
        Key::S => 83,
        Key::T => 84,
        Key::U => 85,
        Key::V => 86,
        Key::W => 87,
        Key::X => 88,
        Key::Y => 89,
        Key::Z => 90,
        Key::F1 => 112,
        Key::F2 => 113,
        Key::F3 => 114,
        Key::F4 => 115,
        Key::F5 => 116,
        Key::F6 => 117,
        Key::F7 => 118,
        Key::F8 => 119,
        Key::F9 => 120,
        Key::F10 => 121,
        Key::F11 => 122,
        Key::F12 => 123,
        Key::F13 => 124,
        Key::F14 => 125,
        Key::F15 => 126,
        Key::F16 => 127,
        Key::F17 => 128,
        Key::F18 => 129,
        Key::F19 => 130,
        Key::F20 => 131,
        Key::Minus => 189,
        Key::Plus => 187,
        Key::Equals => 187,
        Key::Comma => 188,
        Key::Period => 190,
        Key::Slash => 191,
        Key::Backslash => 220,
        Key::Semicolon => 186,
        Key::Quote => 222,
        Key::Backtick => 192,
        Key::OpenBracket => 219,
        Key::CloseBracket => 221,
        _ => return None,
    })
}

/// Map Linux evdev `KEY_*` codes (`input-event-codes.h`) to Windows `VK_*`.
#[cfg(target_os = "linux")]
pub fn evdev_to_vk(code: u16) -> Option<u8> {
    Some(match code {
        1 => 27,                                 // KEY_ESC
        2 => 49,                                 // KEY_1
        3 => 50,                                 // KEY_2
        4 => 51,                                 // KEY_3
        5 => 52,                                 // KEY_4
        6 => 53,                                 // KEY_5
        7 => 54,                                 // KEY_6
        8 => 55,                                 // KEY_7
        9 => 56,                                 // KEY_8
        10 => 57,                                // KEY_9
        11 => 48,                                // KEY_0
        12 => 189,                               // KEY_MINUS
        13 => 187,                               // KEY_EQUAL
        14 => 8,                                 // KEY_BACKSPACE
        15 => 9,                                 // KEY_TAB
        16 => b'Q',                              // KEY_Q
        17 => b'W',                              // KEY_W
        18 => b'E',                              // KEY_E
        19 => b'R',                              // KEY_R
        20 => b'T',                              // KEY_T
        21 => b'Y',                              // KEY_Y
        22 => b'U',                              // KEY_U
        23 => b'I',                              // KEY_I
        24 => b'O',                              // KEY_O
        25 => b'P',                              // KEY_P
        26 => 219,                               // KEY_LEFTBRACE
        27 => 221,                               // KEY_RIGHTBRACE
        28 => 13,                                // KEY_ENTER
        29 | 97 => 17,                           // KEY_LEFTCTRL / KEY_RIGHTCTRL
        30 => b'A',                              // KEY_A
        31 => b'S',                              // KEY_S
        32 => b'D',                              // KEY_D
        33 => b'F',                              // KEY_F
        34 => b'G',                              // KEY_G
        35 => b'H',                              // KEY_H
        36 => b'J',                              // KEY_J
        37 => b'K',                              // KEY_K
        38 => b'L',                              // KEY_L
        39 => 186,                               // KEY_SEMICOLON
        40 => 222,                               // KEY_APOSTROPHE
        41 => 192,                               // KEY_GRAVE
        42 | 54 => 16,                           // KEY_LEFTSHIFT / KEY_RIGHTSHIFT
        43 => 220,                               // KEY_BACKSLASH
        44 => b'Z',                              // KEY_Z
        45 => b'X',                              // KEY_X
        46 => b'C',                              // KEY_C
        47 => b'V',                              // KEY_V
        48 => b'B',                              // KEY_B
        49 => b'N',                              // KEY_N
        50 => b'M',                              // KEY_M
        51 => 188,                               // KEY_COMMA
        52 => 190,                               // KEY_DOT
        53 => 191,                               // KEY_SLASH
        55 => 106,                               // KEY_KPASTERISK
        56 | 100 => 18,                          // KEY_LEFTALT / KEY_RIGHTALT
        57 => 32,                                // KEY_SPACE
        58 => 20,                                // KEY_CAPSLOCK
        59..=68 => (112 + (code - 59)) as u8,    // KEY_F1..KEY_F10
        69 => 144,                               // KEY_NUMLOCK
        70 => 145,                               // KEY_SCROLLLOCK
        71 => 103,                               // KEY_KP7
        72 => 104,                               // KEY_KP8
        73 => 105,                               // KEY_KP9
        74 => 109,                               // KEY_KPMINUS
        75 => 100,                               // KEY_KP4
        76 => 101,                               // KEY_KP5
        77 => 102,                               // KEY_KP6
        78 => 107,                               // KEY_KPPLUS
        79 => 97,                                // KEY_KP1
        80 => 98,                                // KEY_KP2
        81 => 99,                                // KEY_KP3
        82 => 96,                                // KEY_KP0
        83 => 110,                               // KEY_KPDOT
        87 => 122,                               // KEY_F11
        88 => 123,                               // KEY_F12
        96 => 13,                                // KEY_KPENTER
        98 => 111,                               // KEY_KPSLASH
        102 => 36,                               // KEY_HOME
        103 => 38,                               // KEY_UP
        104 => 33,                               // KEY_PAGEUP
        105 => 37,                               // KEY_LEFT
        106 => 39,                               // KEY_RIGHT
        107 => 35,                               // KEY_END
        108 => 40,                               // KEY_DOWN
        109 => 34,                               // KEY_PAGEDOWN
        110 => 45,                               // KEY_INSERT
        111 => 46,                               // KEY_DELETE
        119 => 19,                               // KEY_PAUSE
        125 | 126 => 91,                         // KEY_LEFTMETA / KEY_RIGHTMETA
        183..=194 => (124 + (code - 183)) as u8, // KEY_F13..KEY_F24
        _ => return None,
    })
}

/// Map X11 KeySyms to Windows `VK_*`.
fn keysym_to_vk(sym: u32) -> Option<u8> {
    Some(match sym {
        0x0030..=0x0039 => sym as u8,
        0x0041..=0x005A => sym as u8,
        0x0061..=0x007A => (sym - 0x20) as u8,
        0x0020 => 32,
        0x002C => 188,
        0x002D => 189,
        0x002E => 190,
        0x002F => 191,
        0x003B => 186,
        0x003D => 187,
        0x005B => 219,
        0x005C => 220,
        0x005D => 221,
        0x0060 => 192,
        0x0027 => 222,
        0xFF08 => 8,  // BackSpace
        0xFF09 => 9,  // Tab
        0xFF0D => 13, // Return
        0xFF13 => 19, // Pause
        0xFF14 => 145,
        0xFF1B => 27, // Escape
        0xFF50 => 36, // Home
        0xFF51 => 37, // Left
        0xFF52 => 38, // Up
        0xFF53 => 39, // Right
        0xFF54 => 40, // Down
        0xFF55 => 33, // Page_Up
        0xFF56 => 34, // Page_Down
        0xFF57 => 35, // End
        0xFF63 => 45, // Insert
        0xFFFF => 46, // Delete
        0xFF7F => 144,
        0xFF8D => 13,  // KP_Enter
        0xFFAA => 106, // KP_Multiply
        0xFFAB => 107, // KP_Add
        0xFFAD => 109, // KP_Subtract
        0xFFAE => 110, // KP_Decimal
        0xFFAF => 111, // KP_Divide
        0xFFB0..=0xFFB9 => (96 + (sym - 0xFFB0)) as u8,
        0xFFBE..=0xFFD5 => (112 + (sym - 0xFFBE)) as u8, // F1..F24
        0xFFE1 | 0xFFE2 => 16,                           // Shift_L/R
        0xFFE3 | 0xFFE4 => 17,                           // Control_L/R
        0xFFE5 => 20,                                    // Caps_Lock
        0xFFE9 | 0xFFEA => 18,                           // Alt_L/R
        0xFFEB | 0xFFEC => 91,                           // Super_L/R
        _ => return None,
    })
}

/// A newly pressed VK together with all currently held normalized VKs.
#[derive(Clone, Debug)]
pub struct ChordEvent {
    pub trigger_vk: u8,
    pub held: BTreeSet<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Evdev(usize),
    X11,
    WindowOnly,
}

impl Backend {
    pub fn label(self) -> String {
        match self {
            Self::Evdev(n) => localized_format!("Global (evdev · {n})", "Globali (evdev · {n})"),
            Self::X11 => tr("Global (X11)").into(),
            Self::WindowOnly => tr("Window only").into(),
        }
    }
}

#[derive(Clone)]
struct CompiledEntry {
    key: usize,
    description: String,
    hotkeys: Vec<Hotkey>,
    watch: Option<Watch>,
    toggleable: bool,
}

enum HotkeyOutcome {
    /// A script toggle that could not start, with an untranslated reason.
    Refused(String, &'static str, Instant),
    Status(String, Instant),
    DataMutated,
}

#[derive(Default)]
struct SharedRuntime {
    session: Option<Arc<Session>>,
    freezer: Option<Arc<Freezer>>,
    /// Script symbols with the manual ones on top.
    symbols: BTreeMap<String, u64>,
    manual_symbols: BTreeMap<String, u64>,
    scripts: Arc<Background>,
    entries: Vec<CompiledEntry>,
    last_fired: BTreeMap<(usize, usize), Instant>,
    outcomes: VecDeque<HotkeyOutcome>,
}

impl SharedRuntime {
    fn push_outcome(&mut self, outcome: HotkeyOutcome) {
        if self.outcomes.len() >= MAX_OUTCOMES {
            self.outcomes.pop_front();
        }
        self.outcomes.push_back(outcome);
    }

    fn push_status(&mut self, text: String) {
        self.push_outcome(HotkeyOutcome::Status(text, Instant::now()));
    }
}

/// Start a script toggle. Its result reaches the window through
/// [`Background`]; values and freezes see the new symbols right away.
fn toggle_script(
    shared: &Arc<Mutex<SharedRuntime>>,
    scripts: &Arc<Background>,
    key: usize,
    action: u8,
    label: String,
    ctx: Option<&Context>,
) -> bool {
    let want = match action {
        3 => Some(true),
        4 => Some(false),
        _ => None,
    };
    let runtime = Arc::clone(shared);
    let done_label = label.clone();
    let started = scripts.toggle(ctx, key, want, move |symbols, error| {
        let mut rt = runtime.lock().unwrap_or_else(|e| e.into_inner());
        rt.symbols.clone_from(symbols);
        let manual = rt.manual_symbols.clone();
        rt.symbols.extend(manual);
        if let Some(freezer) = &rt.freezer {
            freezer.set_symbols(rt.symbols.clone());
        }
        rt.push_outcome(HotkeyOutcome::DataMutated);
        rt.push_status(match error {
            Some(error) => {
                let line = error.lines().next().unwrap_or_default();
                format!("{done_label}: {line}")
            }
            None => done_label,
        });
    });
    match started {
        Ok(started) => started,
        Err(reason) => {
            let mut rt = shared.lock().unwrap_or_else(|e| e.into_inner());
            rt.push_outcome(HotkeyOutcome::Refused(label, reason, Instant::now()));
            drop(rt);
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
            false
        }
    }
}

fn dispatch_chord_bg(
    shared: &Arc<Mutex<SharedRuntime>>,
    suppress_typing: &Typing,
    event: &ChordEvent,
    ctx: Option<&Context>,
) -> bool {
    if suppress_typing.active() {
        return false;
    }
    let now = Instant::now();
    // Collect matching tasks under lock, then execute memory/script I/O without holding lock.
    let (session, freezer, symbols, scripts, tasks) = {
        let mut rt = shared.lock().unwrap_or_else(|e| e.into_inner());
        let Some(session) = rt.session.as_ref().filter(|s| s.is_writable()).cloned() else {
            return false;
        };
        let mut tasks = Vec::new();
        {
            let SharedRuntime {
                entries,
                last_fired,
                ..
            } = &mut *rt;
            for entry in entries.iter() {
                for (hi, hk) in entry.hotkeys.iter().enumerate() {
                    if hk.keys.is_empty() {
                        continue;
                    }
                    let mut trigger_in_chord = false;
                    let mut all_held = true;
                    for &k in &hk.keys {
                        let norm = normalize_vk(k);
                        if norm == event.trigger_vk {
                            trigger_in_chord = true;
                        }
                        if !event.held.contains(&norm) {
                            all_held = false;
                            break;
                        }
                    }
                    if trigger_in_chord && all_held {
                        let slot = (entry.key, hi);
                        if last_fired
                            .get(&slot)
                            .is_some_and(|t| now.duration_since(*t) < DEBOUNCE)
                        {
                            continue;
                        }
                        last_fired.insert(slot, now);
                        tasks.push((entry.clone(), hk.clone()));
                    }
                }
            }
        }
        if tasks.is_empty() {
            return false;
        }
        (
            session,
            rt.freezer.clone(),
            rt.symbols.clone(),
            Arc::clone(&rt.scripts),
            tasks,
        )
    };

    let sample_now = |plan: &Watch, syms: &BTreeMap<String, u64>| -> Option<String> {
        session
            .observe(&[plan], syms)
            .ok()?
            .into_iter()
            .next()?
            .ok()
            .map(|r| r.editable)
    };

    let mut any_fired = false;
    for (entry, hk) in tasks {
        let key = entry.key;
        let action = hk.action.unwrap_or(0);
        let chord_label = format_chord(&hk.keys);
        let desc = &entry.description;
        match action {
            0..=4 => {
                if entry.toggleable {
                    let label = format!("{chord_label} → {desc}");
                    any_fired |= toggle_script(shared, &scripts, key, action, label, ctx);
                } else if let Some(plan) = &entry.watch
                    && let Some(f) = &freezer
                {
                    let is_frozen = f.contains(key);
                    let want_freeze = match action {
                        3 => {
                            if is_frozen {
                                continue;
                            }
                            true
                        }
                        4 => {
                            if !is_frozen {
                                continue;
                            }
                            false
                        }
                        _ => !is_frozen,
                    };
                    if want_freeze {
                        if let Some(val) = sample_now(plan, &symbols)
                            && f.set(key, plan.clone(), val).is_ok()
                        {
                            let mut rt = shared.lock().unwrap_or_else(|e| e.into_inner());
                            rt.push_outcome(HotkeyOutcome::DataMutated);
                            rt.push_outcome(HotkeyOutcome::Status(
                                format!("{chord_label} → {desc}"),
                                Instant::now(),
                            ));
                            any_fired = true;
                        }
                    } else if f.remove(key) {
                        let mut rt = shared.lock().unwrap_or_else(|e| e.into_inner());
                        rt.push_outcome(HotkeyOutcome::DataMutated);
                        rt.push_outcome(HotkeyOutcome::Status(
                            format!("{chord_label} → {desc}"),
                            Instant::now(),
                        ));
                        any_fired = true;
                    }
                }
            }
            5 => {
                if !hk.value.is_empty()
                    && let Some(plan) = &entry.watch
                {
                    let ok = if let Some(f) = &freezer
                        && f.contains(key)
                    {
                        f.set(key, plan.clone(), hk.value.clone()).is_ok()
                    } else {
                        session.write_watch(plan, &symbols, &hk.value).is_ok()
                    };
                    if ok {
                        let mut rt = shared.lock().unwrap_or_else(|e| e.into_inner());
                        rt.push_outcome(HotkeyOutcome::DataMutated);
                        rt.push_outcome(HotkeyOutcome::Status(
                            format!("{chord_label} → {desc} = {}", hk.value),
                            Instant::now(),
                        ));
                        any_fired = true;
                    }
                }
            }
            6 | 7 => {
                if !hk.value.is_empty()
                    && let Some(plan) = &entry.watch
                {
                    let cur = freezer
                        .as_ref()
                        .and_then(|f| f.value(key))
                        .or_else(|| sample_now(plan, &symbols));
                    if let Some(cur) = cur
                        && let Some(next) = apply_delta(&cur, &hk.value, action == 6)
                    {
                        let ok = if let Some(f) = &freezer
                            && f.contains(key)
                        {
                            f.set(key, plan.clone(), next.clone()).is_ok()
                        } else {
                            session.write_watch(plan, &symbols, &next).is_ok()
                        };
                        if ok {
                            let mut rt = shared.lock().unwrap_or_else(|e| e.into_inner());
                            rt.push_outcome(HotkeyOutcome::DataMutated);
                            rt.push_outcome(HotkeyOutcome::Status(
                                format!("{chord_label} → {desc} = {next}"),
                                Instant::now(),
                            ));
                            any_fired = true;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if any_fired && let Some(ctx) = ctx {
        ctx.request_repaint();
    }
    any_fired
}

struct ListenerHandle {
    backend: Backend,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for ListenerHandle {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(target_os = "linux")]
fn sysfs_has_bit(hex_words: &str, bit: usize) -> bool {
    let bits_per_word = usize::BITS as usize;
    let word_idx = bit / bits_per_word;
    let bit_in_word = bit % bits_per_word;
    let words: Vec<&str> = hex_words.split_whitespace().collect();
    let Some(raw) = words.iter().rev().nth(word_idx) else {
        return false;
    };
    usize::from_str_radix(raw, 16)
        .ok()
        .is_some_and(|w| (w & (1usize << bit_in_word)) != 0)
}

#[cfg(target_os = "linux")]
fn open_evdev_keyboards() -> Vec<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let Ok(entries) = std::fs::read_dir("/sys/class/input") else {
        return Vec::new();
    };
    let mut devices = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with("event") || !name[5..].bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let caps_dir = entry.path().join("device/capabilities");
        let Ok(ev_caps) = std::fs::read_to_string(caps_dir.join("ev")) else {
            continue;
        };
        if !sysfs_has_bit(&ev_caps, 1) {
            continue;
        }
        let Ok(key_caps) = std::fs::read_to_string(caps_dir.join("key")) else {
            continue;
        };
        if !sysfs_has_bit(&key_caps, 30) && !sysfs_has_bit(&key_caps, 59) {
            continue;
        }
        let dev_path = format!("/dev/input/{name}");
        if let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(0o4000) // O_NONBLOCK
            .open(&dev_path)
        {
            devices.push(file);
        }
    }
    devices
}

#[cfg(target_os = "linux")]
fn start_evdev_listener(
    ctx: Context,
    runtime: Arc<Mutex<SharedRuntime>>,
    suppress_typing: Arc<Typing>,
) -> Option<ListenerHandle> {
    use std::io::Read;
    let mut devices = open_evdev_keyboards();
    if devices.is_empty() {
        return None;
    }
    let count = devices.len();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let worker = thread::Builder::new()
        .name("hotkeys-evdev".into())
        .spawn(move || {
            const EV_SIZE: usize = std::mem::size_of::<usize>() * 2 + 8;
            let mut buf = [0u8; EV_SIZE * 16];
            let mut held = BTreeSet::new();
            while !stop_flag.load(Relaxed) {
                let mut got_any = false;
                for dev in &mut devices {
                    loop {
                        match dev.read(&mut buf) {
                            Ok(n) if n >= EV_SIZE => {
                                got_any = true;
                                for chunk in buf[..n].as_chunks::<EV_SIZE>().0 {
                                    let ev_type = u16::from_ne_bytes(
                                        chunk[EV_SIZE - 8..EV_SIZE - 6].try_into().unwrap(),
                                    );
                                    let code = u16::from_ne_bytes(
                                        chunk[EV_SIZE - 6..EV_SIZE - 4].try_into().unwrap(),
                                    );
                                    let value = i32::from_ne_bytes(
                                        chunk[EV_SIZE - 4..EV_SIZE].try_into().unwrap(),
                                    );
                                    if ev_type == 1
                                        && let Some(vk) = evdev_to_vk(code)
                                    {
                                        let vk = normalize_vk(vk);
                                        if value == 1 {
                                            if held.insert(vk) {
                                                let ev = ChordEvent {
                                                    trigger_vk: vk,
                                                    held: held.clone(),
                                                };
                                                dispatch_chord_bg(
                                                    &runtime,
                                                    &suppress_typing,
                                                    &ev,
                                                    Some(&ctx),
                                                );
                                            }
                                        } else if value == 0 {
                                            held.remove(&vk);
                                        }
                                    }
                                }
                            }
                            _ => break,
                        }
                    }
                }
                if !got_any {
                    thread::sleep(Duration::from_millis(15));
                }
            }
        })
        .ok()?;
    Some(ListenerHandle {
        backend: Backend::Evdev(count),
        stop,
        worker: Some(worker),
    })
}

fn start_x11_listener(
    ctx: Context,
    runtime: Arc<Mutex<SharedRuntime>>,
    suppress_typing: Arc<Typing>,
) -> Option<ListenerHandle> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt;
    use x11rb::rust_connection::RustConnection;
    let (conn, _) = RustConnection::connect(None).ok()?;
    let min_kc = conn.setup().min_keycode;
    let max_kc = conn.setup().max_keycode;
    let count = max_kc.saturating_sub(min_kc).saturating_add(1);
    let mapping = conn
        .get_keyboard_mapping(min_kc, count)
        .ok()?
        .reply()
        .ok()?;
    let per_kc = usize::from(mapping.keysyms_per_keycode).max(1);
    let mut kc_to_vk = [None; 256];
    for i in 0..usize::from(count) {
        let kc = usize::from(min_kc) + i;
        if kc >= 256 {
            break;
        }
        let base = i * per_kc;
        for col in 0..per_kc.min(2) {
            if let Some(&sym) = mapping.keysyms.get(base + col)
                && let Some(vk) = keysym_to_vk(sym)
            {
                kc_to_vk[kc] = Some(normalize_vk(vk));
                break;
            }
        }
    }
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let worker = thread::Builder::new()
        .name("hotkeys-x11".into())
        .spawn(move || {
            let mut prev = BTreeSet::new();
            while !stop_flag.load(Relaxed) {
                let Ok(cookie) = conn.query_keymap() else {
                    break;
                };
                let Ok(reply) = cookie.reply() else {
                    break;
                };
                let mut curr = BTreeSet::new();
                for (byte_idx, &bits) in reply.keys.iter().enumerate() {
                    if bits == 0 {
                        continue;
                    }
                    for bit in 0..8 {
                        if (bits & (1 << bit)) != 0 {
                            let kc = byte_idx * 8 + bit;
                            if let Some(vk) = kc_to_vk.get(kc).copied().flatten() {
                                curr.insert(vk);
                            }
                        }
                    }
                }
                for &vk in curr.difference(&prev) {
                    let ev = ChordEvent {
                        trigger_vk: vk,
                        held: curr.clone(),
                    };
                    dispatch_chord_bg(&runtime, &suppress_typing, &ev, Some(&ctx));
                }
                prev = curr;
                thread::sleep(Duration::from_millis(25));
            }
        })
        .ok()?;
    Some(ListenerHandle {
        backend: Backend::X11,
        stop,
        worker: Some(worker),
    })
}

fn start_listener(
    ctx: Context,
    runtime: Arc<Mutex<SharedRuntime>>,
    suppress_typing: Arc<Typing>,
) -> Option<ListenerHandle> {
    #[cfg(target_os = "linux")]
    if let Some(handle) = start_evdev_listener(
        ctx.clone(),
        Arc::clone(&runtime),
        Arc::clone(&suppress_typing),
    ) {
        return Some(handle);
    }
    start_x11_listener(ctx, runtime, suppress_typing)
}

#[derive(Default)]
pub struct Manager {
    enabled: bool,
    listener: Option<ListenerHandle>,
    runtime: Arc<Mutex<SharedRuntime>>,
    suppress_typing: Arc<Typing>,
    pub last_event: Option<(String, Instant)>,
}

impl Manager {
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn backend(&self) -> Backend {
        self.listener
            .as_ref()
            .map_or(Backend::WindowOnly, |l| l.backend)
    }

    pub fn set_enabled(&mut self, enabled: bool, ctx: &Context) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        self.runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_fired
            .clear();
        if enabled {
            self.listener = start_listener(
                ctx.clone(),
                Arc::clone(&self.runtime),
                Arc::clone(&self.suppress_typing),
            );
        } else {
            self.listener = None;
            let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            rt.session = None;
            rt.freezer = None;
            rt.scripts = Default::default();
            rt.entries.clear();
            rt.outcomes.clear();
        }
    }

    pub fn disable(&mut self) {
        self.enabled = false;
        self.listener = None;
        self.suppress_typing.set(false);
        let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        rt.session = None;
        rt.freezer = None;
        rt.scripts = Default::default();
        rt.entries.clear();
        rt.last_fired.clear();
        rt.outcomes.clear();
    }

    fn drain_egui_events(ctx: &Context) -> Vec<ChordEvent> {
        let mut events = Vec::new();
        ctx.input(|input| {
            let mut mods = BTreeSet::new();
            if input.modifiers.ctrl || input.modifiers.command {
                mods.insert(17);
            }
            if input.modifiers.shift {
                mods.insert(16);
            }
            if input.modifiers.alt {
                mods.insert(18);
            }
            for ev in &input.events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    ..
                } = ev
                    && let Some(vk) = egui_key_to_vk(*key)
                {
                    let mut held = mods.clone();
                    held.insert(vk);
                    events.push(ChordEvent {
                        trigger_vk: vk,
                        held,
                    });
                }
            }
        });
        events
    }
}

pub fn count_table_hotkeys(table: &Table) -> usize {
    table.entries.iter().map(|e| e.hotkeys().len()).sum()
}

pub fn apply_delta(current: &str, delta: &str, add: bool) -> Option<String> {
    let cur_trim = current.trim();
    let delta_trim = delta.trim();
    if let (Ok(a), Ok(b)) = (cur_trim.parse::<i64>(), delta_trim.parse::<i64>()) {
        let next = if add {
            a.checked_add(b)?
        } else {
            a.checked_sub(b)?
        };
        return Some(next.to_string());
    }
    let a = cur_trim.parse::<f64>().ok()?;
    let b = delta_trim.parse::<f64>().ok()?;
    let next = if add { a + b } else { a - b };
    if !next.is_finite() {
        return None;
    }
    Some(format!("{next}"))
}

/// Modal editor for an entry's `<Hotkeys>`.
pub struct Dialog {
    index: usize,
    title: String,
    items: Vec<Hotkey>,
    recording: Option<usize>,
    error: Option<String>,
}

impl Dialog {
    pub fn new(index: usize, title: String, items: Vec<Hotkey>) -> Self {
        Self {
            index,
            title,
            items,
            recording: None,
            error: None,
        }
    }

    fn capture_recorded_chord(ctx: &Context) -> Option<Vec<u8>> {
        let mut captured = None;
        ctx.input(|input| {
            let mut mods = Vec::new();
            if input.modifiers.ctrl || input.modifiers.command {
                mods.push(17u8);
            }
            if input.modifiers.alt {
                mods.push(18u8);
            }
            if input.modifiers.shift {
                mods.push(16u8);
            }
            for ev in &input.events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    ..
                } = ev
                {
                    if *key == Key::Escape {
                        captured = Some(Vec::new());
                        return;
                    }
                    if let Some(vk) = egui_key_to_vk(*key) {
                        let mut chord = mods.clone();
                        if !chord.contains(&vk) {
                            chord.push(vk);
                        }
                        if chord.len() <= 5 {
                            captured = Some(chord);
                            return;
                        }
                    }
                }
            }
        });
        captured
    }

    fn action_choices() -> [(u8, &'static str); 6] {
        [
            (0, "Toggle Activation"),
            (3, "Activate"),
            (4, "Deactivate"),
            (5, "Set Value"),
            (6, "Increase Value"),
            (7, "Decrease Value"),
        ]
    }
}

impl Editor {
    pub fn open_hotkey_editor(&mut self, index: usize) {
        if let Some(entry) = self.table.entries.get(index) {
            let title = if entry.description.value.is_empty() {
                format!("#{}", entry.id)
            } else {
                entry.description.value.clone()
            };
            self.hotkey_dialog = Some(Dialog::new(index, title, entry.hotkeys().to_vec()));
        }
    }

    pub fn draw_hotkey_dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.hotkey_dialog.take() else {
            return;
        };
        if let Some(slot) = dialog.recording
            && let Some(chord) = Dialog::capture_recorded_chord(ctx)
        {
            if !chord.is_empty()
                && let Some(item) = dialog.items.get_mut(slot)
            {
                item.keys = chord;
            }
            dialog.recording = None;
        }
        let mut apply = false;
        let mut cancel = false;
        let modal = egui::Modal::new("edit-hotkeys".into()).show(ctx, |ui| {
            ui.set_width(520.);
            ui.heading(format!("{} — {}", tr("Hotkeys"), dialog.title));
            ui.colored_label(
                MUTED,
                tr("Hotkeys only run while enabled in the live session bar."),
            );
            ui.separator();
            let mut remove_idx = None;
            egui::ScrollArea::vertical()
                .max_height(280.)
                .show(ui, |ui| {
                    if dialog.items.is_empty() {
                        ui.weak(tr("No hotkeys configured for this entry."));
                    }
                    for (i, item) in dialog.items.iter_mut().enumerate() {
                        ui.push_id(("hk-row", i), |ui| {
                            crate::desktop::panel().show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let is_rec = dialog.recording == Some(i);
                                    let btn_label = if is_rec {
                                        tr("Press keys… (Esc to cancel)").into()
                                    } else {
                                        format_chord(&item.keys)
                                    };
                                    let btn = if is_rec {
                                        egui::Button::new(
                                            RichText::new(btn_label).color(INK).strong(),
                                        )
                                        .fill(AMBER)
                                    } else {
                                        egui::Button::new(RichText::new(btn_label).monospace())
                                    };
                                    if ui.add(btn).clicked() {
                                        dialog.recording = if is_rec { None } else { Some(i) };
                                    }
                                    let mut act = item.action.unwrap_or(0);
                                    let act_label =
                                        Hotkey::action_name(act).unwrap_or("Toggle Activation");
                                    egui::ComboBox::from_id_salt(("hk-act", i))
                                        .width(155.)
                                        .selected_text(tr(act_label))
                                        .show_ui(ui, |ui| {
                                            for (code, name) in Dialog::action_choices() {
                                                ui.selectable_value(&mut act, code, tr(name));
                                            }
                                        });
                                    item.action = Some(act);
                                    if ui.button(tr("Remove")).clicked() {
                                        remove_idx = Some(i);
                                    }
                                });
                                if matches!(item.action, Some(5..=7)) {
                                    ui.horizontal(|ui| {
                                        ui.label(tr("Value"));
                                        ui.add(
                                            TextEdit::singleline(&mut item.value)
                                                .desired_width(120.)
                                                .hint_text(tr("e.g. 100")),
                                        );
                                        ui.label(tr("Description"));
                                        ui.add(
                                            TextEdit::singleline(&mut item.description)
                                                .desired_width(f32::INFINITY)
                                                .hint_text(tr("Optional")),
                                        );
                                    });
                                } else {
                                    ui.horizontal(|ui| {
                                        ui.label(tr("Description"));
                                        ui.add(
                                            TextEdit::singleline(&mut item.description)
                                                .desired_width(f32::INFINITY)
                                                .hint_text(tr("Optional")),
                                        );
                                    });
                                }
                            });
                            ui.add_space(3.);
                        });
                    }
                });
            if let Some(i) = remove_idx {
                dialog.items.remove(i);
                if dialog.recording == Some(i) {
                    dialog.recording = None;
                }
            }
            if ui.button(tr("Add hotkey")).clicked() {
                let next_id = dialog
                    .items
                    .iter()
                    .filter_map(|h| h.id)
                    .max()
                    .map_or(0, |id| id + 1);
                dialog.items.push(Hotkey {
                    id: Some(next_id),
                    keys: vec![112], // F1 default
                    action: Some(0),
                    value: String::new(),
                    description: String::new(),
                });
                dialog.recording = Some(dialog.items.len() - 1);
            }
            if let Some(err) = &dialog.error {
                ui.colored_label(Color32::LIGHT_RED, crate::desktop::i18n::diagnostic(err));
            }
            ui.separator();
            ui.horizontal(|ui| {
                apply = ui
                    .add(
                        egui::Button::new(RichText::new(tr("Apply")).color(INK).strong())
                            .fill(ACCENT),
                    )
                    .clicked();
                cancel = ui.button(tr("Cancel")).clicked();
            });
        });
        if apply {
            match self.table.set_hotkeys(dialog.index, dialog.items.clone()) {
                Ok(Some(old)) => {
                    self.organization.remember_value(dialog.index, old);
                    ctx.request_repaint();
                    return;
                }
                Ok(None) => return,
                Err(err) => dialog.error = Some(err.to_string()),
            }
        }
        if !cancel && (!modal.should_close() || dialog.recording.is_some()) {
            self.hotkey_dialog = Some(dialog);
        }
    }

    /// Keep the background hotkey worker synchronized with the current table,
    /// live session, freezer, scripts, and typing focus state, apply any
    /// outcomes produced while the window was hidden, and handle focused-window
    /// fallback chords.
    pub fn sync_and_dispatch_hotkeys(
        &mut self,
        ctx: &Context,
        session: Option<&Arc<Session>>,
        manager: &mut Manager,
        capture_window: bool,
    ) {
        let focused = ctx.input(|i| i.focused);
        let suppress = focused && (ctx.text_edit_focused() || self.hotkey_dialog.is_some());
        manager.suppress_typing.set(suppress);

        if !manager.enabled() {
            return;
        }
        if suppress {
            ctx.request_repaint_after(TYPING_REFRESH);
        }

        // First drain outcomes executed autonomously on the background thread.
        let outcomes: Vec<HotkeyOutcome> = {
            let mut rt = manager.runtime.lock().unwrap_or_else(|e| e.into_inner());
            rt.outcomes.drain(..).collect()
        };
        let mut need_watch_refresh = false;
        for outcome in outcomes {
            match outcome {
                HotkeyOutcome::Status(msg, at) => {
                    manager.last_event = Some((msg, at));
                }
                HotkeyOutcome::Refused(label, reason, at) => {
                    manager.last_event = Some((format!("{label}: {}", tr(reason)), at));
                }
                HotkeyOutcome::DataMutated => {
                    need_watch_refresh = true;
                }
            }
        }
        if need_watch_refresh {
            self.watches.refresh();
        }

        // Sync fresh runtime snapshot for the background listener thread.
        let freezer = self.watches.ensure_freezer();
        let symbols = self.watches.effective_symbols();
        self.scripts.publish_to_hotkeys(&self.table);
        let compiled: Vec<CompiledEntry> = self
            .table
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.hotkeys().is_empty())
            .map(|(idx, e)| {
                let key = e.key();
                let desc = if e.description.value.is_empty() {
                    format!("#{}", e.id)
                } else {
                    e.description.value.clone()
                };
                CompiledEntry {
                    key,
                    description: desc,
                    hotkeys: e.hotkeys().to_vec(),
                    watch: self.table.watch(idx).ok(),
                    toggleable: crate::desktop::scripts::is_toggleable(&self.table, idx),
                }
            })
            .collect();
        {
            let mut rt = manager.runtime.lock().unwrap_or_else(|e| e.into_inner());
            rt.session = session.cloned();
            rt.freezer = freezer;
            // A toggle that just finished has newer symbols than this frame.
            if !self.scripts.background().busy() {
                rt.symbols = symbols;
            }
            rt.manual_symbols.clone_from(self.watches.manual_symbols());
            rt.scripts = Arc::clone(self.scripts.background());
            rt.entries = compiled;
        }

        // Fallback for when no global listener is available.
        if capture_window && !suppress {
            for ev in &Manager::drain_egui_events(ctx) {
                dispatch_chord_bg(&manager.runtime, &manager.suppress_typing, ev, Some(ctx));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chord_formatting_and_delta_math_work() {
        assert_eq!(format_chord(&[112, 17]), "Ctrl+F1");
        assert_eq!(format_chord(&[160, 18, 97]), "Alt+Shift+Numpad1");
        assert_eq!(apply_delta("100", "25", true).as_deref(), Some("125"));
        assert_eq!(apply_delta("100", "25", false).as_deref(), Some("75"));
        assert_eq!(apply_delta("10.5", "2.5", true).as_deref(), Some("13"));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn background_hotkey_dispatch_writes_without_gui_and_suppresses_while_typing() {
        use cheat_star::scan::Process;
        use std::io::{BufRead, BufReader, Write};
        use std::process::{Command, Stdio};

        if std::env::var_os("CHEAT_STAR_HOTKEY_BG_FIXTURE").is_some() {
            let val = Box::new(std::sync::atomic::AtomicI32::new(1234));
            let addr = &*val as *const std::sync::atomic::AtomicI32 as u64;
            println!("ready {addr}");
            let _ = std::io::stdout().flush();
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                match line.trim() {
                    "READ" => {
                        println!("{}", val.load(Relaxed));
                        let _ = std::io::stdout().flush();
                    }
                    "QUIT" => {
                        println!("OK");
                        let _ = std::io::stdout().flush();
                        break;
                    }
                    _ => {}
                }
            }
            return;
        }

        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "desktop::hotkeys::tests::background_hotkey_dispatch_writes_without_gui_and_suppresses_while_typing",
                "--nocapture",
            ])
            .env("CHEAT_STAR_HOTKEY_BG_FIXTURE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id();
        let mut stdin = child.stdin.take().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let addr = lines
            .by_ref()
            .map(Result::unwrap)
            .find_map(|s| s.strip_prefix("ready ").and_then(|v| v.parse::<u64>().ok()))
            .unwrap();

        let proc = Process::by_pid(pid).unwrap();
        let session = Arc::new(proc.attach_writable().unwrap());
        let freezer =
            Arc::new(Freezer::new(Arc::clone(&session), Freezer::DEFAULT_INTERVAL).unwrap());
        let table = Table::parse(format!(
            r#"<CheatTable><CheatEntries>
            <CheatEntry><ID>1</ID><Description>"Score"</Description><VariableType>4 Bytes</VariableType><Address>{addr:X}</Address>
            <Hotkeys><Hotkey><Action>Set Value</Action><Keys><Key>17</Key><Key>112</Key></Keys><Value>7777</Value><ID>0</ID></Hotkey></Hotkeys>
            </CheatEntry>
            </CheatEntries></CheatTable>"#
        ))
        .unwrap();

        let runtime = Arc::new(Mutex::new(SharedRuntime {
            session: Some(Arc::clone(&session)),
            freezer: Some(freezer),
            entries: vec![CompiledEntry {
                key: table.entries[0].key(),
                description: "Score".into(),
                hotkeys: table.entries[0].hotkeys().to_vec(),
                watch: Some(table.watch(0).unwrap()),
                toggleable: false,
            }],
            ..Default::default()
        }));
        let suppress = Typing::default();
        suppress.set(true);
        let ev = ChordEvent {
            trigger_vk: 112,
            held: BTreeSet::from([17, 112]),
        };

        // Suppressed while typing in Cheat Star: must NOT fire or queue!
        assert!(!dispatch_chord_bg(&runtime, &suppress, &ev, None));
        assert!(runtime.lock().unwrap().outcomes.is_empty());

        // Window loses focus (game focused / window hidden): fires directly on background thread!
        suppress.set(false);
        assert!(dispatch_chord_bg(&runtime, &suppress, &ev, None));
        // Immediate repeat is debounced.
        assert!(!dispatch_chord_bg(&runtime, &suppress, &ev, None));

        writeln!(stdin, "READ").unwrap();
        stdin.flush().unwrap();
        assert_eq!(lines.next().unwrap().unwrap().trim(), "7777");

        writeln!(stdin, "QUIT").unwrap();
        stdin.flush().unwrap();
        assert_eq!(lines.next().unwrap().unwrap().trim(), "OK");
        assert!(child.wait().unwrap().success());
    }

    const F1: &str = "<Hotkeys><Hotkey><Action>Toggle Activation</Action><Keys><Key>112</Key></Keys><ID>0</ID></Hotkey></Hotkeys>";

    fn script(id: u32, body: &str, extra: &str) -> String {
        format!(
            "<CheatEntry><ID>{id}</ID><Description>\"S{id}\"</Description><VariableType>Auto Assembler Script</VariableType><AssemblerScript><![CDATA[{body}]]></AssemblerScript>{extra}</CheatEntry>"
        )
    }

    fn lua(name: &str) -> String {
        format!("{{$lua}}\n[ENABLE]\nprint('{name} on')\n[DISABLE]\nprint('{name} off')\n")
    }

    /// An editor attached to a throwaway process, drawn only on request.
    struct Hidden {
        child: std::process::Child,
        session: Arc<Session>,
        doc: Editor,
        manager: Manager,
        ctx: Context,
    }

    impl Drop for Hidden {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    impl Hidden {
        fn new(entries: &str) -> Self {
            let child = std::process::Command::new("sleep")
                .arg("60")
                .spawn()
                .unwrap();
            thread::sleep(Duration::from_millis(100));
            let process = cheat_star::scan::Process::by_pid(child.id()).unwrap();
            let session = Arc::new(process.attach_writable().unwrap());
            let xml = format!("<CheatTable><CheatEntries>{entries}</CheatEntries></CheatTable>");
            let mut doc = Editor::new(Table::parse(xml).unwrap(), None);
            doc.watches.bind(Some(&session));
            doc.scripts.bind(Some(&session));
            Self {
                child,
                session,
                doc,
                manager: Manager {
                    enabled: true,
                    ..Default::default()
                },
                ctx: Context::default(),
            }
        }

        /// One visible frame, optionally with the cursor in a text field.
        /// Returns how soon the next frame is due.
        fn frame(&mut self, events: Vec<egui::Event>, typing: bool) -> Duration {
            let input = egui::RawInput {
                events,
                focused: true,
                ..Default::default()
            };
            let ctx = self.ctx.clone();
            let mut output = ctx.run_ui(input, |ui| {
                if typing {
                    ui.text_edit_singleline(&mut String::new()).request_focus();
                }
                let ctx = ui.ctx().clone();
                self.doc.poll_scripts(&ctx);
                self.doc.sync_and_dispatch_hotkeys(
                    &ctx,
                    Some(&self.session),
                    &mut self.manager,
                    true,
                );
            });
            output.textures_delta.clear();
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        }

        /// Press F1 the way the global listener does, without any frame.
        fn press(&self) -> bool {
            let event = ChordEvent {
                trigger_vk: 112,
                held: BTreeSet::from([112]),
            };
            let fired = dispatch_chord_bg(
                &self.manager.runtime,
                &self.manager.suppress_typing,
                &event,
                None,
            );
            self.settle();
            thread::sleep(DEBOUNCE + Duration::from_millis(20));
            fired
        }

        fn settle(&self) {
            let deadline = Instant::now() + Duration::from_secs(10);
            while self
                .doc
                .table
                .entries
                .iter()
                .any(|e| self.doc.scripts.is_running(e.key()))
            {
                assert!(Instant::now() < deadline, "script did not finish");
                thread::sleep(Duration::from_millis(5));
            }
        }

        fn active(&self) -> Vec<bool> {
            let entries = &self.doc.table.entries;
            entries
                .iter()
                .map(|e| self.doc.scripts.is_active(e.key()))
                .collect()
        }

        fn log(&self) -> Vec<&str> {
            let lines = self.doc.scripts.lua_log().iter();
            lines.map(String::as_str).collect()
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn hotkey_starts_the_first_lua_script_while_the_window_is_hidden() {
        let mut app = Hidden::new(&script(1, &lua("one"), F1));
        app.doc.scripts.set_allow_scripts(true);
        app.frame(vec![], false);
        // On, off and on again without a single frame in between.
        for _ in 0..3 {
            assert!(app.press());
        }
        app.frame(vec![], false);
        assert_eq!(app.log(), ["one on", "one off", "one on"]);
        assert_eq!(app.active(), [true]);
        // The window keeps using the VM that the hotkey started.
        let (ctx, table) = (app.ctx.clone(), app.doc.table.clone());
        app.doc.scripts.toggle(&ctx, &table, 0).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.doc.scripts.busy() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
            app.frame(vec![], false);
        }
        assert_eq!(app.log(), ["one on", "one off", "one on", "one off"]);
        assert_eq!(app.active(), [false]);
        // And hotkeys go on from what the window did.
        assert!(app.press());
        app.frame(vec![], false);
        assert_eq!(app.active(), [true]);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn hotkey_toggles_a_group_with_its_children_while_the_window_is_hidden() {
        let cave = "[ENABLE]\nalloc(cv,64)\ncv:\n dd 1\n[DISABLE]\ndealloc(cv)\n";
        let children = script(2, &lua("child"), "") + &script(3, cave, "");
        let mut app = Hidden::new(&format!(
            "<CheatEntry><ID>1</ID><Description>\"G\"</Description><Options moActivateChildrenAsWell=\"1\" moDeactivateChildrenAsWell=\"1\"/><GroupHeader>1</GroupHeader>{F1}<CheatEntries>{children}</CheatEntries></CheatEntry>"
        ));
        app.doc.scripts.set_allow_scripts(true);
        app.frame(vec![], false);
        assert!(app.press());
        app.frame(vec![], false);
        assert_eq!(app.active(), [true; 3]);
        assert!(app.press());
        app.frame(vec![], false);
        assert_eq!(app.active(), [false; 3]);
        assert_eq!(app.log(), ["child on", "child off"]);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn hotkey_in_the_focused_window_starts_scripts_and_explains_refusals() {
        let mut app = Hidden::new(&script(1, &lua("one"), F1));
        let key = |pressed| egui::Event::Key {
            key: Key::F1,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Default::default(),
        };
        app.frame(vec![], false);
        app.frame(vec![key(true)], false);
        app.frame(vec![key(false)], false);
        let shown = app.manager.last_event.as_ref().unwrap().0.clone();
        assert!(shown.contains("Allow scripts"), "{shown}");
        assert_eq!(app.active(), [false]);

        app.doc.scripts.set_allow_scripts(true);
        thread::sleep(DEBOUNCE);
        app.frame(vec![], false);
        app.frame(vec![key(true)], false);
        app.settle();
        app.frame(vec![], false);
        assert_eq!(app.active(), [true]);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn hotkeys_recover_when_the_window_disappears_while_typing() {
        let mut app = Hidden::new(&script(1, &lua("one"), F1));
        app.doc.scripts.set_allow_scripts(true);
        app.frame(vec![], true);
        let next = app.frame(vec![], true);
        // A visible window renews the mute well before it expires.
        assert!(next <= TYPING_REFRESH, "{next:?}");
        assert!(!app.press());
        // Hidden: no more frames, so nothing can say that typing ended.
        thread::sleep(TYPING_TIMEOUT);
        assert!(app.press());
        app.frame(vec![], false);
        assert_eq!(app.active(), [true]);
    }
}
