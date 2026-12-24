//! Native event loop. On isolated Xvfb send keys via XTest and wait for
//! winit delivery. Other backends use deterministic egui input.
use super::*;
use crate::desktop::{App, i18n::Language};
use egui::{Event, Key, Modifiers};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdout, Command, Stdio},
};

struct Flow {
    app: App,
    child: Child,
    output: BufReader<ChildStdout>,
    step: u8,
    awaiting: VecDeque<Key>,
    x11: bool,
    start: Instant,
    dir: tempfile::TempDir,
    done: Arc<std::sync::atomic::AtomicBool>,
}
impl Drop for Flow {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}
impl Flow {
    fn new(done: Arc<std::sync::atomic::AtomicBool>) -> Self {
        let (child, output) = Self::spawn_fixture();
        let mut app = App::default();
        let lang = if std::env::var("CHEAT_STAR_LANG").unwrap() == "it" {
            Language::Italian
        } else {
            Language::English
        };
        app.settings.test_language(lang);
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("input.CT");
        cheat_star::Table::empty().save_copy(&input).unwrap();
        let copy = dir.path().join("copy.CT");
        if let Some(paths) = std::env::var_os("CHEAT_STAR_TEST_CHOOSER") {
            std::fs::File::create_new(paths)
                .unwrap()
                .write_all(dir.path().as_os_str().as_encoded_bytes())
                .unwrap();
        } else {
            app.file_choices
                .extend([input, copy.clone(), copy, dir.path().join("recovered.CT")]);
        }
        Self {
            app,
            child,
            output,
            step: 0,
            x11: std::env::var_os("CHEAT_STAR_TEST_X11").is_some(),
            awaiting: VecDeque::new(),
            start: Instant::now(),
            dir,
            done,
        }
    }
    fn spawn_fixture() -> (Child, BufReader<ChildStdout>) {
        let mut child = Command::new(std::env::var_os("CHEAT_STAR_FIXTURE").unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&line).unwrap()["pid"],
            child.id()
        );
        (child, output)
    }
    fn send(&mut self, cmd: &str) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{cmd}").unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "OK");
    }
    fn events(&mut self, ctx: &egui::Context) -> Vec<Event> {
        use Key::*;
        let key = |key, modifiers| {
            [true, false]
                .into_iter()
                .map(|pressed| Event::Key {
                    key,
                    modifiers,
                    physical_key: None,
                    pressed,
                    repeat: false,
                })
                .collect()
        };
        let ctrl = Modifiers::COMMAND;
        let none = Modifiers::NONE;
        assert!(
            self.start.elapsed() < Duration::from_secs(45),
            "Timeout at step {}",
            self.step
        );
        let s = &self.app.scanner;
        let doc = || self.app.doc.as_ref().unwrap();
        let events = match self.step {
            0 if std::env::var_os("CHEAT_STAR_TEST_CHOOSER").is_some() => key(O, ctrl),
            0 => vec![],
            1 => key(O, ctrl),
            2 => {
                assert!(doc().table.entries.is_empty());
                key(K, ctrl)
            }
            3 => {
                assert!(s.picker_open);
                vec![Event::Text(self.child.id().to_string())]
            }
            4 => key(Enter, none),
            5 => {
                assert_eq!(s.selected.as_ref().unwrap().pid, self.child.id());
                key(L, ctrl)
            }
            6 => vec![Event::Text("713942875".into())],
            7 => {
                assert_eq!(s.value, "713942875");
                key(F5, none)
            }
            8 if s.busy() => return vec![],
            8 if self.x11 => {
                // Real key delivery can outlast an entire refinement.
                // Cancellation is tested separately with deterministic input.
                assert!(s.results.is_some(), "{:?}", s.error);
                self.step = 10;
                return vec![];
            }
            8 => {
                assert!(s.results.is_some(), "{:?}", s.error);
                key(F6, none)
            }
            9 => key(Escape, none),
            10 if s.busy() => return vec![],
            10 => {
                assert!(s.results.is_some() && s.history.is_empty());
                self.send("INC score 2");
                key(L, ctrl)
            }
            11 => vec![Event::Text("713942877".into())],
            12 => key(F6, none),
            13 if s.busy() => return vec![],
            13 => {
                assert_eq!(
                    s.results.as_ref().unwrap().snapshot.count(),
                    1,
                    "{} {:?}",
                    s.value,
                    s.error
                );
                assert_eq!(s.history.len(), 1);
                key(Enter, ctrl)
            }
            14 if doc().watches.status_text(0) == Some("…") => return vec![],
            14 => {
                assert_eq!(doc().watches.value(0), Some("713942877"));
                key(N, ctrl)
            }
            15 => {
                assert!(self.app.pending.is_some());
                key(Escape, none)
            }
            16 => {
                assert!(self.app.pending.is_none());
                assert!(doc().table.changed());
                key(D, ctrl | Modifiers::SHIFT)
            }
            17 => {
                assert!(s.session.is_none() && doc().watches.value(0).is_none());
                key(S, ctrl)
            }
            18 => {
                assert!(self.dir.path().join("copy.CT").exists());
                assert!(!doc().table.changed());
                key(N, ctrl)
            }
            19 => {
                assert!(doc().table.entries.is_empty());
                key(O, ctrl)
            }
            20 => {
                assert_eq!(doc().table.entries.len(), 1);
                key(K, ctrl)
            }
            21 => vec![Event::Text(self.child.id().to_string())],
            22 => key(Enter, none),
            23 => key(L, ctrl),
            24 => vec![Event::Text("713942877".into())],
            25 => key(F5, none),
            26 if s.busy() => return vec![],
            26 => {
                assert!(s.session.is_some());
                self.send("QUIT");
                self.child.wait().unwrap();
                vec![]
            }
            27 if s.session.is_some() => return vec![],
            27 => {
                assert!(s.results.is_none() && s.error.is_some());
                assert!(s.selected.is_none() && s.history.is_empty());
                assert_eq!(doc().watches.value(0), None);
                assert_eq!(doc().table.entries.len(), 1);
                (self.child, self.output) = Self::spawn_fixture();
                key(K, ctrl)
            }
            28 => vec![Event::Text(self.child.id().to_string())],
            29 => key(Enter, none),
            30 => key(L, ctrl),
            31 => vec![Event::Text("713942875".into())],
            32 => key(F5, none),
            33 if s.busy() => return vec![],
            33 => {
                assert_eq!(s.session.as_ref().unwrap().process().pid, self.child.id());
                assert_eq!(s.results.as_ref().unwrap().snapshot.count(), 1);
                assert!(s.error.is_none() && s.history.is_empty());
                key(Enter, ctrl)
            }
            34 if doc().watches.status_text(1) == Some("…") => return vec![],
            34 => {
                assert_eq!(doc().table.entries.len(), 2);
                assert_eq!(doc().watches.value(0), None);
                assert_eq!(doc().watches.value(1), Some("713942875"));
                key(S, ctrl)
            }
            _ => {
                assert!(!doc().table.changed());
                assert_eq!(
                    cheat_star::Table::open(&self.dir.path().join("recovered.CT"))
                        .unwrap()
                        .entries
                        .len(),
                    2
                );
                self.done.store(true, std::sync::atomic::Ordering::SeqCst);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return vec![];
            }
        };
        self.step += 1;
        events
    }
}
fn digit_keys(text: &str) -> VecDeque<Key> {
    text.chars()
        .map(|digit| Key::from_name(&digit.to_string()).unwrap())
        .collect()
}

fn consume_releases(awaiting: &mut VecDeque<Key>, events: &[Event]) {
    for event in events {
        if let Event::Key {
            key,
            pressed: false,
            ..
        } = event
            && awaiting.front() == Some(key)
        {
            awaiting.pop_front();
        }
    }
}

#[test]
fn repeated_digits_wait_for_the_whole_x11_sequence() {
    let mut keys = digit_keys("713942877");
    for (i, key) in digit_keys("713942877").into_iter().enumerate() {
        consume_releases(
            &mut keys,
            &[Event::Key {
                key,
                pressed: false,
                physical_key: None,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert_eq!(keys.len(), 8 - i);
    }
}

impl eframe::App for Flow {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if !self.x11 {
            input.events = self.events(ctx);
            return;
        }
        assert!(
            self.start.elapsed() < Duration::from_secs(45),
            "X11 delivery timeout at {} {:?}",
            self.step,
            self.awaiting
        );
        if !self.awaiting.is_empty() {
            consume_releases(&mut self.awaiting, &input.events);
            // Give the editor this frame to process the final character.
            return;
        }
        if self.start.elapsed() < Duration::from_millis(300) {
            return;
        }
        let events = self.events(ctx);
        let (command, keys) = match events.first() {
            None => return,
            Some(Event::Key { key, modifiers, .. }) => (
                format!(
                    "{}{}{:?}",
                    if modifiers.command { "ctrl+" } else { "" },
                    if modifiers.shift { "shift+" } else { "" },
                    key
                ),
                VecDeque::from([*key]),
            ),
            Some(Event::Text(text)) => (text.clone(), digit_keys(text)),
            _ => panic!("Unexpected test input"),
        };
        eprintln!("X11 step {}", self.step);
        let status = Command::new("python3")
            .args(["packaging/x11-keys.py", &command])
            .status()
            .unwrap();
        assert!(status.success());
        self.awaiting = keys;
    }
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.app.draw(ui);
        ui.ctx().request_repaint_after(Duration::from_millis(15));
    }
}
#[test]
#[ignore = "native display and fixture required, use packaging/desktop-check.sh"]
fn native_keyboard() {
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let finished = done.clone();
    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(|builder| {
            if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                use winit::platform::wayland::EventLoopBuilderExtWayland;
                builder.with_wayland().with_any_thread(true);
            } else {
                use winit::platform::x11::EventLoopBuilderExtX11;
                builder.with_x11().with_any_thread(true);
            }
        })),
        ..Default::default()
    };
    eframe::run_native(
        "Cheat Star · keyboard test",
        options,
        Box::new(move |cc| {
            crate::desktop::style(&cc.egui_ctx);
            Ok(Box::new(Flow::new(finished)))
        }),
    )
    .unwrap();
    assert!(done.load(std::sync::atomic::Ordering::SeqCst));
}
