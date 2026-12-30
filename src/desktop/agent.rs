//! AI agents that work in this window. See `terminal/mcp/window.rs`.
use crate::desktop::{ACCENT, AMBER, App, Editor, MUTED, Pending, SURFACE, i18n, i18n::tr};
use crate::terminal::mcp::{
    Effect,
    window::{self, Answer, Ask, Lent, Level, Link, Listener, Switched, What},
};
use anyhow::{Context as _, Result, anyhow, bail, ensure};
use cheat_star::{
    Entry, Table,
    scan::{AccessMode, Session},
};
use eframe::egui::{Button, Context, Frame, Panel, RichText, Ui};
use std::{
    path::PathBuf,
    sync::{Arc, Weak, atomic::Ordering::SeqCst, mpsc},
    time::{Duration, Instant},
};

const GONE: &str = "The user has deleted this entry in the meantime";

/// An answer that needs more than one frame.
enum Waiting {
    /// The game is opened again with write access.
    Writes(Ask),
    Script(Box<Running>),
}

/// A script that an agent has switched.
struct Running {
    ask: Ask,
    key: usize,
    enable: bool,
    started: Instant,
    /// Lines of output before it.
    seen: u64,
    /// Scripts for other code that may run just this once.
    accepted: Vec<String>,
}

/// A script may wait for an answer of the user for as long as they like.
const SCRIPT_PATIENCE: Duration = Duration::from_secs(120);

#[derive(Default)]
pub(super) struct Agent {
    link: Arc<Link>,
    listener: Option<Listener>,
    asks: Option<mpsc::Receiver<Ask>>,
    waiting: Option<Waiting>,
    /// The running tool, then the last one.
    tool: Option<(&'static str, bool)>,
    error: Option<String>,
    /// Wakes the window, also while it is hidden.
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    /// The game that the running call works on.
    lent: Weak<Session>,
    #[cfg(test)]
    pub(super) socket: Option<PathBuf>,
}

impl Agent {
    /// A refused script then belongs to the answer for the agent.
    pub(super) fn runs_script(&self) -> bool {
        matches!(self.waiting, Some(Waiting::Script(_)))
    }

    /// Disconnect agents before the program ends. A watch that stays behind
    /// would crash the game.
    pub(super) fn close(&mut self) {
        self.disconnect();
        let started = Instant::now();
        while self.link.serving() > 0 && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Closes the connections and cancels a running search.
    fn disconnect(&mut self) {
        self.listener = None;
        self.asks = None;
        self.waiting = None;
        self.tool = None;
    }

    fn socket(&self) -> Result<PathBuf> {
        #[cfg(test)]
        if let Some(path) = &self.socket {
            return Ok(path.clone());
        }
        window::socket()
    }

    pub(super) fn wake_with(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        self.wake = Some(Arc::new(wake));
    }

    pub(super) fn level(&self) -> Level {
        self.link.level()
    }

    pub(super) fn set_level(&mut self, level: Level, ctx: &Context) {
        self.error = None;
        if level == Level::Off {
            self.disconnect();
        } else if self.listener.is_none() {
            self.link = Arc::new(self.link.renewed());
            let (send, asks) = mpsc::channel();
            let repaint = ctx.clone();
            let wake = self.wake.clone();
            let started = self.socket().and_then(|path| {
                Listener::start(path, self.link.clone(), send, move || {
                    repaint.request_repaint();
                    if let Some(wake) = &wake {
                        wake();
                    }
                })
            });
            match started {
                Ok(listener) => {
                    self.listener = Some(listener);
                    self.asks = Some(asks);
                }
                Err(err) => {
                    self.error = Some(i18n::engine(&err));
                    return;
                }
            }
        }
        self.link.set_level(level);
    }

    /// The user has taken back a permission in another place.
    pub(super) fn only_read(&mut self) {
        if self.level() == Level::Write {
            self.link.set_level(Level::Read);
        }
    }
}

/// The command that adds this program to Claude Code.
fn setup_command() -> String {
    let quoted = |path: PathBuf| format!("'{}'", path.display().to_string().replace('\'', r"'\''"));
    let program = match std::env::var_os("APPIMAGE") {
        Some(image) => format!("{} --appimage-extract-and-run", quoted(image.into())),
        None => quoted(std::env::current_exe().unwrap_or_else(|_| "cheat-star".into())),
    };
    format!("claude mcp add cheat-star -- {program} --mcp")
}

impl Editor {
    fn active_keys(&self) -> Vec<usize> {
        let keys = self.table.entries.iter().map(Entry::key);
        keys.filter(|key| self.scripts.is_active(*key)).collect()
    }

    /// Something is being edited that an exchanged table would break.
    fn being_edited(&self) -> bool {
        self.dialog.is_some()
            || self.script_dialog.is_some()
            || self.hotkey_dialog.is_some()
            || self.batch_edit.is_some()
            || self.repair.is_some()
            || self.batch.is_some()
    }
}

impl App {
    /// Answer agents. Also runs while the window is hidden.
    pub(super) fn serve_agents(&mut self, ctx: &Context) {
        if self.agent.listener.is_none() {
            return;
        }
        self.agent.link.looked(self.scanner.session.as_ref());
        if let Some(waiting) = self.agent.waiting.take() {
            self.go_on(waiting, ctx);
        }
        while self.agent.waiting.is_none() {
            let asks = self.agent.asks.as_ref();
            let Some(ask) = asks.and_then(|asks| asks.try_recv().ok()) else {
                break;
            };
            // The end of a call counts even if nobody waits for the answer.
            if !ask.given_up.load(SeqCst) || matches!(ask.what, What::End { .. }) {
                self.answer(ask, ctx);
            }
            ctx.request_repaint();
        }
        if self.agent.waiting.is_some() {
            ctx.request_repaint_after(Duration::from_millis(25));
        }
    }

    fn go_on(&mut self, waiting: Waiting, ctx: &Context) {
        match waiting {
            Waiting::Writes(ask) => {
                self.scanner.poll_attach(ctx);
                if self.scanner.busy() {
                    self.agent.waiting = Some(Waiting::Writes(ask));
                    return;
                }
                let seen = match &ask.what {
                    What::Begin { seen, .. } => *seen,
                    _ => 0,
                };
                // The user may have taken the permission back while it opened.
                let allowed = self.agent.link.allows(Effect::Game);
                let lent = allowed.and_then(|()| self.lend(seen)).and_then(|lent| {
                    let writable = lent.session.as_ref().is_none_or(|s| s.is_writable());
                    ensure!(writable, "The game could not be opened for writing");
                    Ok(Answer::Lent(Box::new(lent)))
                });
                let _ = ask.reply.send(lent);
            }
            Waiting::Script(running) => {
                let Some(doc) = &mut self.doc else {
                    let _ = running.ask.reply.send(Err(anyhow!("The table was closed")));
                    return;
                };
                if doc.poll_scripts(ctx) {
                    self.scanner.visible.invalidate();
                }
                if doc.scripts.busy() && running.started.elapsed() < SCRIPT_PATIENCE {
                    self.agent.waiting = Some(Waiting::Script(running));
                    return;
                }
                for script in &running.accepted {
                    doc.scripts.revoke_version(script);
                }
                let (ask, key, enable) = (running.ask, running.key, running.enable);
                if doc.scripts.busy() {
                    let _ = ask.reply.send(Err(anyhow!(
                        "The script is still running, or it waits for an answer of the user in the window. Ask them, then call status"
                    )));
                    return;
                }
                let done = if let Some(refused) = doc.scripts.take_refused() {
                    let place = refused.mismatches.first();
                    Err(anyhow!(
                        "Not activated, because the script seems made for another version of the game. At {} it expects {}, but the game has {}. Try repair_table",
                        place.map_or("?", |p| &p.address),
                        place.map_or("?", |p| &p.expected),
                        place.map_or("?", |p| &p.found),
                    ))
                } else if doc.scripts.is_active(key) == enable {
                    let mut seen = running.seen;
                    Ok(Answer::Switched(Switched {
                        messages: doc.scripts.lines_since(&mut seen),
                        active: doc.active_keys(),
                        seen,
                    }))
                } else {
                    let why = doc.scripts.error(key).unwrap_or("The script did not run");
                    Err(anyhow!("{why}"))
                };
                let _ = ask.reply.send(done);
            }
        }
    }

    fn answer(&mut self, ask: Ask, ctx: &Context) {
        // Forms and answers of the user come first.
        let Ask {
            what,
            reply,
            given_up,
        } = ask;
        let again = |what| Ask {
            what,
            reply: reply.clone(),
            given_up: given_up.clone(),
        };
        let now = self.scanner.session.as_ref().map(Arc::downgrade);
        let same = now.unwrap_or_default().ptr_eq(&self.agent.lent);
        if let Some(effect) = what.effect()
            && let Err(err) = self.agent.link.allows(effect)
        {
            let _ = reply.send(Err(err));
            return;
        }
        let done = match what {
            What::Begin { tool, effect, seen } => match self.begin(effect, ctx) {
                Ok(true) => {
                    self.agent.tool = Some((tool, true));
                    self.lend(seen).map(|lent| Answer::Lent(Box::new(lent)))
                }
                Ok(false) => {
                    self.agent.tool = Some((tool, true));
                    let ask = again(What::Begin { tool, effect, seen });
                    self.agent.waiting = Some(Waiting::Writes(ask));
                    return;
                }
                Err(err) => Err(err),
            },
            What::Found(_)
            | What::UndoScan
            | What::Switch { .. }
            | What::Freeze { .. }
            | What::Table(..)
                if !same =>
            {
                Err(anyhow!(
                    "The user has opened or closed a game in the meantime"
                ))
            }
            What::Switch {
                key,
                enable,
                force,
                seen,
            } => match self.switch(key, enable, force, ctx) {
                Ok(accepted) => {
                    let ask = again(What::Switch {
                        key,
                        enable,
                        force,
                        seen,
                    });
                    self.agent.waiting = Some(Waiting::Script(Box::new(Running {
                        ask,
                        key,
                        enable,
                        started: Instant::now(),
                        seen,
                        accepted,
                    })));
                    return;
                }
                Err(err) => Err(err),
            },
            What::Open(path) => self.open_for_agent(path).map(Answer::Opened),
            What::End { effect } => {
                if let Some((_, running)) = &mut self.agent.tool {
                    *running = false;
                }
                if effect == Effect::Game {
                    self.scanner.game_changed();
                    if let Some(doc) = &mut self.doc {
                        doc.watches.refresh();
                    }
                }
                Ok(Answer::Done)
            }
            other => self.change(other, ctx).map(|()| Answer::Done),
        };
        let _ = reply.send(done);
    }

    /// Whether a tool can start now. `false` means after a wait.
    fn begin(&mut self, effect: Effect, ctx: &Context) -> Result<bool> {
        ensure!(
            !self.scanner.busy(),
            "A scan is running in the window. Try again when it is finished"
        );
        ensure!(
            self.pending.is_none() && self.consent.is_none(),
            "The window is waiting for an answer of the user. Ask them to give it, then try again"
        );
        if effect != Effect::Read
            && let Some(doc) = &self.doc
        {
            ensure!(
                !doc.scripts.busy(),
                "A script is running in the window. Try again when it is finished"
            );
            ensure!(
                !doc.being_edited(),
                "The user is editing the table in a dialog. Try again when it is closed"
            );
        }
        let read_only = |s: &Arc<Session>| !s.is_writable();
        if effect == Effect::Game && self.scanner.session.as_ref().is_some_and(read_only) {
            // The user has allowed this with the level of the agent.
            self.scanner.change_access(ctx, AccessMode::ReadWrite);
            return Ok(false);
        }
        Ok(true)
    }

    fn lend(&mut self, mut seen: u64) -> Result<Lent> {
        let session = self.scanner.session.clone();
        self.agent.link.looked(session.as_ref());
        self.agent.lent = session.as_ref().map(Arc::downgrade).unwrap_or_default();
        let (results, earlier) = self.scanner.lend();
        let mut lent = Lent {
            session,
            results,
            earlier,
            limit_mib: self.scanner.limit_mib.unwrap_or(512),
            ..Default::default()
        };
        if let Some(doc) = &mut self.doc {
            doc.watches.bind(self.scanner.session.as_ref());
            doc.scripts.bind(self.scanner.session.as_ref());
            lent.symbols = doc.watches.effective_symbols();
            for key in doc.table.entries.iter().map(Entry::key) {
                if let Some(value) = doc.watches.frozen_value(key) {
                    lent.frozen.insert(key, value);
                }
                if let Some(error) = doc.watches.freeze_error(key) {
                    lent.frozen_errors.insert(key, error);
                }
            }
            lent.active = doc.active_keys();
            lent.messages = doc.scripts.lines_since(&mut seen);
            lent.table = Some(doc.table.clone());
        }
        lent.seen = seen;
        Ok(lent)
    }

    /// Returns the scripts that were accepted for this time.
    fn switch(
        &mut self,
        key: usize,
        enable: bool,
        force: bool,
        ctx: &Context,
    ) -> Result<Vec<String>> {
        let doc = self.doc.as_mut().context("No table is open")?;
        let index = doc.position(key).context(GONE)?;
        doc.watches.bind(self.scanner.session.as_ref());
        doc.scripts.bind(self.scanner.session.as_ref());
        doc.scripts.set_allow_scripts(true);
        ensure!(
            !doc.scripts.busy() && doc.scripts.is_active(key) != enable,
            "The script was switched in the window in the meantime"
        );
        let mut accepted = Vec::new();
        if force {
            let end = doc.table.entries[index].end;
            for entry in &doc.table.entries[index..end] {
                if let Some(script) = &entry.script
                    && doc.scripts.accept_version(script.clone())
                {
                    accepted.push(script.clone());
                }
            }
        }
        if let Err(why) = doc.scripts.toggle(ctx, &doc.table, index) {
            for script in &accepted {
                doc.scripts.revoke_version(script);
            }
            bail!("{why}");
        }
        Ok(accepted)
    }

    fn open_for_agent(&mut self, path: PathBuf) -> Result<usize> {
        ensure!(
            !self.must_ask(&Pending::Open(path.clone())),
            "The open table has active scripts, or changes that are not saved in the window. Ask the user to save or close it there"
        );
        let table = Table::open(&path)?;
        let entries = table.entries.len();
        self.show_table(table, path);
        Ok(entries)
    }

    fn change(&mut self, what: What, ctx: &Context) -> Result<()> {
        match what {
            What::Found(found) => self.scanner.show_found(found)?,
            What::UndoScan => self.scanner.undo_scan()?,
            What::Table(before, table) => self.exchange_table(&before, *table)?,
            What::Save(path) => {
                let doc = self.doc.as_ref().context("No table is open")?;
                ensure!(!path.exists(), "Choose a new file name");
                // Only a copy: the user decides about their table, and can
                // still undo what the agent has changed.
                doc.table.save_copy(&path)?;
                self.settings.remember(&path);
            }
            What::Freeze { key, value } => {
                let doc = self.doc.as_mut().context("No table is open")?;
                let index = doc.position(key).context(GONE)?;
                let plan = doc.table.watch(index)?;
                doc.watches.freeze(key, plan, value)?;
            }
            What::Unfreeze(key) => {
                if let Some(doc) = &mut self.doc {
                    match key {
                        Some(key) => doc.watches.unfreeze(key),
                        None => doc.watches.unfreeze_all(),
                    }
                }
            }
            What::Begin { .. } | What::Switch { .. } | What::Open(_) | What::End { .. } => {
                unreachable!("answered before")
            }
        }
        ctx.request_repaint();
        Ok(())
    }

    fn exchange_table(&mut self, before: &str, table: Table) -> Result<()> {
        let Some(doc) = &mut self.doc else {
            ensure!(before.is_empty(), "The table was closed");
            self.home = None;
            let mut doc = Editor::new(table, None);
            doc.watches.bind(self.scanner.session.as_ref());
            doc.scripts.bind(self.scanner.session.as_ref());
            self.doc = Some(doc);
            return Ok(());
        };
        ensure!(
            !doc.being_edited() && !doc.scripts.busy() && doc.table.to_xml()? == before,
            "The user has changed the table in the meantime. Call read_table, then try again"
        );
        doc.exchange_table(table);
        Ok(())
    }

    /// The switch for agents, small enough for the top bar.
    pub(super) fn agent_menu(&mut self, ui: &mut Ui) {
        let level = self.agent.level();
        let title = RichText::new(tr("AI"));
        let title = match level {
            Level::Off => title,
            Level::Read => title.color(ACCENT).strong(),
            Level::Write => title.color(AMBER).strong(),
        };
        let mut chosen = level;
        ui.menu_button(title, |ui| {
            ui.set_width(300.);
            ui.strong(tr("AI agent"));
            ui.label(tr(
                "Let an AI agent such as Claude Code work in this window, on the open game and table.",
            ));
            ui.radio_value(&mut chosen, Level::Off, tr("Off"));
            ui.radio_value(&mut chosen, Level::Read, tr("Only read the game"));
            ui.radio_value(&mut chosen, Level::Write, tr("Can change the game"))
                .on_hover_text(tr(
                    "The agent can write values and run scripts. Save your game first.",
                ));
            ui.separator();
            ui.colored_label(
                MUTED,
                tr("What it reads goes to the provider of the AI model."),
            );
            if ui
                .button(tr("Copy setup for Claude Code"))
                .on_hover_text(tr("Needed once. Paste the command into a terminal."))
                .clicked()
            {
                ui.ctx().copy_text(setup_command());
                ui.close();
            }
        })
        .response
        .on_hover_text(tr("AI agent"));
        if chosen != level {
            self.agent.set_level(chosen, ui.ctx());
        }
        if let Some(error) = self.agent.error.take() {
            self.error = Some(error);
        }
    }

    /// What agents do, with a way to stop them.
    pub(super) fn agent_bar(&mut self, ui: &mut Ui) {
        let level = self.agent.level();
        if level == Level::Off {
            return;
        }
        let color = if level == Level::Write { AMBER } else { ACCENT };
        let mut stop = false;
        Panel::bottom("agent")
            .resizable(false)
            .frame(Frame::new().fill(SURFACE).inner_margin(5))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(
                        color,
                        if level == Level::Write {
                            tr("AI agent can change the game")
                        } else {
                            tr("AI agent only reads the game")
                        },
                    );
                    if self.agent.link.paused() {
                        ui.colored_label(AMBER, tr("The agent has paused the game"));
                    }
                    match self.agent.tool {
                        Some((tool, true)) => {
                            ui.spinner();
                            ui.label(tool);
                        }
                        Some((tool, false)) => {
                            ui.colored_label(MUTED, format!("{} {tool}", tr("Last:")));
                        }
                        None if self.agent.link.agents() > 0 => {
                            ui.colored_label(MUTED, tr("Connected"));
                        }
                        None => {
                            ui.colored_label(MUTED, tr("Waiting for an agent"));
                        }
                    }
                    stop = ui
                        .add(Button::new(tr("Stop")))
                        .on_hover_text(tr(
                            "Disconnect the agent. Active scripts and frozen values stay as they are.",
                        ))
                        .clicked();
                });
            });
        if stop {
            self.agent.set_level(Level::Off, ui.ctx());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{
        style,
        tests::{click, frame, label},
    };
    use cheat_star::scan::Launched;
    use serde_json::{Value, json};
    use std::{
        io::{BufRead, BufReader, ErrorKind, Write},
        os::unix::net::UnixStream,
    };

    struct Desk {
        ctx: Context,
        app: App,
        agent: BufReader<UnixStream>,
        _folder: tempfile::TempDir,
    }

    impl Desk {
        /// A window with a game, and an agent that has connected to it.
        fn open(level: &str, game: &Launched) -> Self {
            let folder = tempfile::tempdir().unwrap();
            let socket = folder.path().join("agent.sock");
            let ctx = Context::default();
            style(&ctx);
            let mut app = App::default();
            app.agent.socket = Some(socket.clone());
            app.scanner.select(Some(game.process().clone()));
            assert!(app.scanner.session.is_some());
            click(&ctx, &mut app, "AI");
            click(&ctx, &mut app, level);
            let stream = UnixStream::connect(socket).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_millis(5)))
                .unwrap();
            Self {
                ctx,
                app,
                agent: BufReader::new(stream),
                _folder: folder,
            }
        }

        fn send(&mut self, name: &str, arguments: Value) {
            let call = json!({"name":name,"arguments":arguments});
            writeln!(self.agent.get_mut(), "{call}").unwrap();
        }

        /// Draw frames until the answer is there.
        fn receive(&mut self) -> Result<Value, String> {
            let started = Instant::now();
            let mut line = Vec::new();
            loop {
                assert!(started.elapsed() < Duration::from_secs(20), "no answer");
                self.app.serve_agents(&self.ctx);
                frame(&self.ctx, &mut self.app, vec![]);
                match self.agent.read_until(b'\n', &mut line) {
                    Ok(0) => return Err("closed".into()),
                    Ok(_) => break,
                    Err(e) => assert_eq!(e.kind(), ErrorKind::WouldBlock),
                }
            }
            let answer: Value = serde_json::from_slice(&line).unwrap();
            let text = answer["text"].as_str().unwrap();
            if answer["failed"] == true {
                return Err(text.into());
            }
            Ok(serde_json::from_str(text).unwrap())
        }

        fn call(&mut self, name: &str, arguments: Value) -> Result<Value, String> {
            self.send(name, arguments);
            self.receive()
        }

        fn ok(&mut self, name: &str, arguments: Value) -> Value {
            self.call(name, arguments)
                .unwrap_or_else(|e| panic!("{name}: {e}"))
        }

        fn doc(&self) -> &Editor {
            self.app.doc.as_ref().unwrap()
        }

        fn names(&self) -> Vec<&str> {
            let entries = self.doc().table.entries.iter();
            entries.map(|e| e.description.value.as_str()).collect()
        }
    }

    /// A program that waits, and unused memory in it that can be changed.
    fn game() -> (Launched, String) {
        let mut command = std::process::Command::new("sleep");
        let game = Launched::spawn(command.arg("60")).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let session = game.attach().unwrap();
        let regions = session.readable_regions().unwrap();
        let stack = regions.iter().find(|r| r.name == "[stack]").unwrap();
        (game, format!("{:X}", stack.span.start))
    }

    #[test]
    fn the_user_can_end_a_pause_of_the_agent() {
        let (game, _) = game();
        let mut desk = Desk::open("Can change the game", &game);
        let stopped = || {
            let stat = std::fs::read_to_string(format!("/proc/{}/stat", game.pid())).unwrap();
            stat.rsplit_once(") ").unwrap().1.starts_with('t')
        };
        for leave in [false, true] {
            desk.ok("set_breakpoints", json!({"addresses":[]}));
            desk.ok("debugger_run", json!({"action":"pause"}));
            assert!(stopped());
            let started = Instant::now();
            let text = "The agent has paused the game";
            loop {
                let out = frame(&desk.ctx, &mut desk.app, vec![]);
                if label(&out, text).is_some() {
                    break;
                }
                assert!(started.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(5));
            }
            let level = if leave { Level::Off } else { Level::Read };
            desk.app.agent.set_level(level, &desk.ctx);
            while stopped() || desk.app.agent.link.paused() {
                assert!(started.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(5));
            }
            if !leave {
                desk.app.agent.set_level(Level::Write, &desk.ctx);
            }
        }
    }

    #[test]
    fn an_agent_scans_and_edits_the_open_table() {
        let (game, at) = game();
        let mut desk = Desk::open("Only read the game", &game);
        let status = desk.ok("status", json!({}));
        assert_eq!(status["window"], true);
        assert_eq!(status["game"]["pid"], game.pid());

        // Scans appear in the window, with its history.
        let first = desk.ok("first_scan", json!({"kind":"I32","value":"1"}));
        assert!(first["count"].as_u64().unwrap() > 0);
        let shown = desk.app.scanner.lend().0.unwrap();
        assert_eq!(first["count"], shown.count());
        desk.ok("next_scan", json!({"filter":"changed"}));
        let undone = desk.ok("undo_scan", json!({}));
        assert_eq!(undone["count"], first["count"]);
        assert!(Arc::ptr_eq(&desk.app.scanner.lend().0.unwrap(), &shown));

        // Every change of the table can be undone in the window.
        let entry = json!({"name":"Health","address":at,"kind":"I32"});
        desk.ok("add_address", entry);
        let script = "[ENABLE]\n[DISABLE]\n";
        desk.ok("add_script", json!({"name":"God","script":script}));
        desk.ok("group_entries", json!({"entries":[0,1],"name":"Player"}));
        assert_eq!(desk.names(), ["Player", "Health", "God"]);
        let out = frame(&desk.ctx, &mut desk.app, vec![]);
        assert!(label(&out, "AI agent only reads the game").is_some());
        assert!(label(&out, "Last: group_entries").is_some());
        let undo = crate::desktop::organize::Command::Undo;
        desk.app
            .doc
            .as_mut()
            .unwrap()
            .execute_command(undo)
            .unwrap();
        assert_eq!(desk.names(), ["Health", "God"]);
        let undo = crate::desktop::organize::Command::Undo;
        desk.app
            .doc
            .as_mut()
            .unwrap()
            .execute_command(undo)
            .unwrap();
        assert_eq!(desk.names(), ["Health"]);
        assert_eq!(desk.ok("read_table", json!({}))["count"], 1);

        // Reading is all that the user has allowed.
        let write = json!({"entry":0,"value":"5"});
        let refused = desk.call("write_value", write).unwrap_err();
        assert!(refused.contains("Can change the game"), "{refused}");
        assert!(!desk.app.scanner.session.as_ref().unwrap().is_writable());

        // The user is in the middle of an edit.
        let doc = desk.app.doc.as_mut().unwrap();
        doc.execute_command(crate::desktop::organize::Command::Edit)
            .unwrap();
        assert!(doc.dialog.is_some());
        let busy = desk.call("delete_entries", json!({"entries":[0]}));
        assert!(busy.unwrap_err().contains("editing"));
        desk.app.doc.as_mut().unwrap().dialog = None;

        desk.ok("add_script", json!({"name":"God","script":script}));
        let path = desk._folder.path().join("agent.CT");
        desk.ok("save_table", json!({"path":path}));
        assert!(desk.call("save_table", json!({"path":path})).is_err());
        // A copy takes neither the undo nor the unsaved table from the user.
        assert_eq!(desk.ok("status", json!({}))["unsaved_changes"], false);
        let refused = desk.call("open_table", json!({"path":path}));
        assert!(refused.unwrap_err().contains("Ask the user"));
        assert!(desk.doc().path.is_none());
        let doc = desk.app.doc.as_mut().unwrap();
        doc.execute_command(crate::desktop::organize::Command::Undo)
            .unwrap();
        assert_eq!(desk.names(), ["Health"]);
        desk.app.doc = None;
        assert_eq!(Table::open(&path).unwrap().entries.len(), 2);
        desk.ok("open_table", json!({"path":path}));
        assert_eq!(desk.doc().path.as_deref(), Some(path.as_path()));

        // Another game is for the user to choose.
        let other = desk.call("connect", json!({"pid":1})).unwrap_err();
        assert!(other.contains("Only the user"), "{other}");
        desk.app.scanner.select(None);
        let none = desk.call("list_modules", json!({})).unwrap_err();
        assert!(none.contains("Ask the user"), "{none}");
    }

    #[test]
    fn an_agent_changes_the_game_like_the_user() {
        let (game, at) = game();
        let mut desk = Desk::open("Can change the game", &game);
        desk.ok(
            "add_address",
            json!({"name":"Health","address":at,"kind":"I32"}),
        );
        // The first change opens the game for writing.
        assert!(!desk.app.scanner.session.as_ref().unwrap().is_writable());
        desk.ok("write_value", json!({"entry":0,"value":"41"}));
        let session = desk.app.scanner.session.clone().unwrap();
        assert!(session.is_writable());
        let place = u64::from_str_radix(&at, 16).unwrap();
        let value = |session: &Session| session.read_bytes(place, 4).unwrap();
        assert_eq!(value(&session), 41i32.to_le_bytes());

        desk.ok("freeze", json!({"entry":0,"value":"42"}));
        let key = desk.doc().table.entries[0].key();
        assert_eq!(desk.doc().watches.frozen_value(key).as_deref(), Some("42"));
        assert_eq!(
            desk.ok("status", json!({}))["frozen_entries"][0]["value"],
            "42"
        );
        assert!(desk.call("delete_entries", json!({"entries":[0]})).is_err());
        desk.ok("unfreeze", json!({}));
        assert!(!desk.doc().watches.is_frozen(key));

        let script = format!(
            "[ENABLE]\n{{$lua}}\nif syntaxcheck then return end\nwriteInteger(0x{at}, 77)\nprint('on')\n[DISABLE]\n{{$lua}}\nif syntaxcheck then return end\nwriteInteger(0x{at}, 41)\n"
        );
        desk.ok("add_script", json!({"name":"God","script":script}));
        let on = desk.ok("activate_script", json!({"entry":1}));
        assert_eq!(on["messages"], json!(["on"]), "{on}");
        assert_eq!(value(&session), 77i32.to_le_bytes());
        let key = desk.doc().table.entries[1].key();
        assert!(desk.doc().scripts.is_active(key));
        assert_eq!(desk.ok("status", json!({}))["active_entries"], json!([1]));
        // Undo would lose the way to switch the script off.
        let undo = crate::desktop::organize::Command::Undo;
        let doc = desk.app.doc.as_mut().unwrap();
        assert!(doc.execute_command(undo).is_err());
        desk.ok("deactivate_script", json!({"entry":1}));
        assert_eq!(value(&session), 41i32.to_le_bytes());

        let failing =
            "[ENABLE]\n{$lua}\nif syntaxcheck then return end\nerror('no luck')\n[DISABLE]\n";
        desk.ok("add_script", json!({"name":"Bad","script":failing}));
        let error = desk.call("activate_script", json!({"entry":2}));
        assert!(error.unwrap_err().contains("no luck"));
        let lua = format!("print(readInteger(0x{at}))");
        assert_eq!(desk.ok("run_lua", json!({"code":lua}))["output"], "41");

        // Taking back the permission in the bar also counts for the agent.
        desk.app.execute(Pending::ReadOnly, &desk.ctx.clone());
        assert_eq!(desk.app.agent.level(), Level::Read);
        while desk.app.scanner.busy() {
            frame(&desk.ctx, &mut desk.app, vec![]);
        }
        let write = json!({"entry":0,"value":"1"});
        assert!(desk.call("write_value", write).is_err());
    }

    #[test]
    fn a_call_ends_when_the_user_changes_the_game() {
        let (game, _) = game();
        let mut desk = Desk::open("Only read the game", &game);
        desk.ok("status", json!({}));
        // Another game was opened after the window lent the first one.
        desk.app.scanner.select(None);
        desk.app.scanner.select(Some(game.process().clone()));
        let (reply, answer) = mpsc::channel();
        let ask = Ask {
            what: What::UndoScan,
            reply,
            given_up: Arc::default(),
        };
        desk.app.answer(ask, &desk.ctx.clone());
        let error = answer.recv().unwrap().err().unwrap();
        assert!(error.to_string().contains("opened or closed a game"));
        desk.ok("status", json!({}));
    }

    #[test]
    fn a_permission_taken_back_also_counts_for_waiting_calls() {
        let (game, _) = game();
        let mut desk = Desk::open("Can change the game", &game);
        let ctx = desk.ctx.clone();
        let begin = |desk: &mut Desk| {
            let (reply, answer) = mpsc::channel();
            let what = What::Begin {
                tool: "write_value",
                effect: Effect::Game,
                seen: 0,
            };
            let given_up = Arc::default();
            let ask = Ask {
                what,
                reply,
                given_up,
            };
            desk.app.answer(ask, &ctx);
            answer
        };
        // While the game is opened for writing.
        let answer = begin(&mut desk);
        assert!(desk.app.agent.waiting.is_some());
        desk.app.agent.only_read();
        while desk.app.agent.waiting.is_some() {
            desk.app.serve_agents(&desk.ctx.clone());
        }
        assert!(answer.recv().unwrap().is_err());
        // Before the window has looked at the call.
        assert!(begin(&mut desk).recv().unwrap().is_err());
        assert!(desk.app.agent.waiting.is_none());
    }

    #[test]
    fn a_script_for_another_version_is_explained_to_the_agent() {
        let (game, _) = game();
        let mut desk = Desk::open("Can change the game", &game);
        let at = "\"sleep\"+3000:";
        let script = format!("[ENABLE]\n{at}\ndb 90 90\n[DISABLE]\n{at}\ndb 12 34\n");
        desk.ok("add_script", json!({"name":"Old","script":script.clone()}));
        let refused = desk.call("activate_script", json!({"entry":0}));
        let refused = refused.unwrap_err();
        assert!(refused.contains("another version"), "{refused}");
        assert!(desk.doc().repair.is_none());
        let force = json!({"entry":0,"despite_different_code":true});
        let on = desk.ok("activate_script", force);
        assert_eq!(on["active_entries"], json!([0]));
        let off = desk.ok("deactivate_script", json!({"entry":0}));
        assert_eq!(off["active_entries"], json!([]));
        // The user will still be warned.
        let doc = desk.app.doc.as_mut().unwrap();
        assert!(doc.scripts.accept_version(script));
    }

    #[test]
    fn output_of_scripts_waits_until_the_agent_asks() {
        let (game, _) = game();
        let mut desk = Desk::open("Can change the game", &game);
        let script =
            "[ENABLE]\n{$lua}\nif syntaxcheck then return end\nprint('by the user')\n[DISABLE]\n";
        desk.ok("add_script", json!({"name":"Print","script":script}));
        desk.ok("unfreeze", json!({}));
        let ctx = desk.ctx.clone();
        let session = desk.app.scanner.session.clone();
        let doc = desk.app.doc.as_mut().unwrap();
        doc.scripts.bind(session.as_ref());
        doc.scripts.set_allow_scripts(true);
        doc.scripts.toggle(&ctx, &doc.table, 0).unwrap();
        while desk.doc().scripts.busy() {
            frame(&ctx, &mut desk.app, vec![]);
        }
        desk.ok("read_table", json!({}));
        let status = desk.ok("status", json!({}));
        assert_eq!(status["messages"], json!(["by the user"]));
        let status = desk.ok("status", json!({}));
        assert_eq!(status["messages"], json!([]));
    }

    /// Both real sides of the connection.
    #[test]
    fn the_server_passes_calls_to_the_window() {
        let (game, _) = game();
        let mut desk = Desk::open("Only read the game", &game);
        let path = desk.app.agent.socket.clone();
        let (send, answers) = mpsc::channel();
        let agent = std::thread::spawn(move || {
            let mut front = window::Front::default();
            front.at = path;
            let progress = cheat_star::scan::Progress::default();
            for name in ["status", "write_value"] {
                let arguments = json!({"value":"1","address":"10","kind":"I32"});
                let arguments = if name == "status" {
                    json!({})
                } else {
                    arguments
                };
                send.send(front.call(true, name, &arguments, &progress))
                    .unwrap();
            }
            // Cancelled before the window could start it.
            progress.cancel();
            let scan = json!({"kind":"I8"});
            send.send(front.call(false, "first_scan", &scan, &progress))
                .unwrap();
            // Until the window is closed.
            while !front
                .call(false, "status", &json!({}), &progress)
                .unwrap()
                .1
            {}
        });
        let next = |desk: &mut Desk| {
            loop {
                desk.app.serve_agents(&desk.ctx.clone());
                if let Ok(answer) = answers.recv_timeout(Duration::from_millis(5)) {
                    return answer.unwrap();
                }
            }
        };
        let (status, failed) = next(&mut desk);
        assert!(!failed && status.contains("\"window\":true"), "{status}");
        let (refused, failed) = next(&mut desk);
        assert!(failed && refused.contains("Can change the game"));
        assert_eq!(next(&mut desk), ("Cancelled".into(), true));
        desk.app.agent.close();
        assert_eq!(desk.app.agent.link.serving(), 0);
        agent.join().unwrap();
    }

    #[test]
    fn one_agent_too_many_is_told_why() {
        let (game, _) = game();
        let mut desk = Desk::open("Only read the game", &game);
        desk.ok("status", json!({}));
        let path = desk.app.agent.socket.clone();
        let connect = || UnixStream::connect(path.as_ref().unwrap()).unwrap();
        let others: Vec<_> = (0..7).map(|_| connect()).collect();
        let link = desk.app.agent.link.clone();
        let wait = |count| {
            while link.serving() != count {
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait(8);
        let mut front = window::Front::default();
        front.at = path.clone();
        let progress = cheat_star::scan::Progress::default();
        for _ in 0..2 {
            let refused = front.call(true, "status", &json!({}), &progress);
            let (text, failed) = refused.unwrap();
            assert!(failed && text.contains("already connected"), "{text}");
        }
        assert_eq!(link.serving(), 8);
        // It gets the place of one that leaves.
        drop(others);
        wait(1);
        let next = std::thread::spawn(move || front.call(false, "status", &json!({}), &progress));
        while !next.is_finished() {
            desk.app.serve_agents(&desk.ctx.clone());
            std::thread::sleep(Duration::from_millis(5));
        }
        let (text, failed) = next.join().unwrap().unwrap();
        assert!(!failed, "{text}");
    }

    #[test]
    fn a_call_that_could_not_begin_is_not_shown_as_running() {
        let (game, _) = game();
        let mut desk = Desk::open("Can change the game", &game);
        desk.send(
            "write_value",
            json!({"address":"10","kind":"I32","value":"1"}),
        );
        while desk.app.agent.waiting.is_none() {
            desk.app.serve_agents(&desk.ctx.clone());
        }
        assert!(matches!(desk.app.agent.tool, Some(("write_value", true))));
        desk.app.agent.only_read();
        assert!(desk.receive().is_err());
        let started = Instant::now();
        while matches!(desk.app.agent.tool, Some((_, true))) {
            assert!(started.elapsed() < Duration::from_secs(5));
            desk.app.serve_agents(&desk.ctx.clone());
        }
    }

    #[test]
    fn the_user_stops_an_agent() {
        let (game, _) = game();
        let mut desk = Desk::open("Only read the game", &game);
        let path = desk.app.agent.socket.clone().unwrap();
        // A second window does not take the agents away.
        let mut other = Agent {
            socket: Some(path.clone()),
            ..Default::default()
        };
        other.set_level(Level::Read, &desk.ctx);
        assert_eq!(other.level(), Level::Off);
        assert!(other.error.is_some());
        drop(other);

        desk.ok("status", json!({}));
        assert_eq!(desk.app.agent.link.agents(), 1);
        desk.send("first_scan", json!({"kind":"I8"}));
        std::thread::sleep(Duration::from_millis(20));
        click(&desk.ctx, &mut desk.app, "Stop");
        assert_eq!(desk.app.agent.level(), Level::Off);
        assert_eq!(desk.receive().unwrap_err(), "closed");
        assert!(!path.exists());
        // Nothing of the agent keeps the game open.
        let session = Arc::downgrade(desk.app.scanner.session.as_ref().unwrap());
        desk.app.scanner.select(None);
        let started = Instant::now();
        while session.strong_count() > 0 {
            assert!(started.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
        // It can be switched on again.
        desk.app.agent.set_level(Level::Read, &desk.ctx.clone());
        assert!(path.exists());
    }
}
