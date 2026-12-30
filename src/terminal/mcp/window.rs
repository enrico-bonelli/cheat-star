//! Lets agents work in the open window of Cheat Star instead of on their own.
//!
//! The window listens on a socket that only its user can open. `--mcp` passes
//! each tool call on, one JSON object per line, and gets one line back. For
//! every call the server borrows the game, the table and the results from the
//! window, and hands changes back for the window to make.
#![cfg_attr(not(feature = "gui"), allow(dead_code))]
use super::{Effect, MAX_MESSAGE, MAX_ROWS, Server, Target, definitions, read_line};
use anyhow::{Context, Result, anyhow, bail, ensure};
use cheat_star::{
    Table,
    scan::{Progress, Session, Snapshot},
};
use rustix::net::sockopt::socket_peercred;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::Permissions,
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering::SeqCst},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const MAX_AGENTS: usize = 8;
/// How long the window may draw nothing before a call gives up.
const PATIENCE: Duration = Duration::from_secs(10);

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where the window listens. The folder belongs to the user alone.
pub(crate) fn socket() -> Result<PathBuf> {
    let folder = std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty());
    let folder = folder.context("XDG_RUNTIME_DIR is not set")?;
    Ok(Path::new(&folder).join("cheat-star-agent.sock"))
}

/// What the user allows agents to do in the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Level {
    #[default]
    Off,
    Read,
    Write,
}

/// Shared by the window and the threads that serve agents.
#[derive(Default)]
pub(crate) struct Link {
    level: AtomicU8,
    /// Counts the times the window has looked for requests.
    looks: AtomicU64,
    /// The game that is open in the window.
    session: Mutex<Weak<Session>>,
    /// Belongs to the running tool.
    progress: Mutex<Arc<Progress>>,
    /// Held during a call: agents take turns.
    turn: Mutex<()>,
    /// Threads that serve agents, also of earlier links.
    serving: Arc<AtomicUsize>,
    /// Connections with a number of their own.
    agents: Mutex<Vec<(u64, UnixStream)>>,
    accepted: AtomicU64,
    /// The debugger of an agent has paused the game.
    paused: AtomicBool,
}

impl Link {
    /// A new link, so that a tool that still runs for the old one neither
    /// blocks others nor regains its permission.
    pub fn renewed(&self) -> Self {
        Self {
            serving: self.serving.clone(),
            ..Self::default()
        }
    }

    /// Threads that have not finished, for example with removing a watch.
    pub fn serving(&self) -> usize {
        self.serving.load(SeqCst)
    }

    pub fn allows(&self, effect: Effect) -> Result<()> {
        let level = self.level();
        ensure!(level != Level::Off, "The user has switched the agent off");
        ensure!(
            level == Level::Write || effect != Effect::Game,
            "This changes the game. Only the user can allow this, by choosing “Can change the game” under AI in Cheat Star's window"
        );
        Ok(())
    }

    pub fn level(&self) -> Level {
        match self.level.load(SeqCst) {
            0 => Level::Off,
            1 => Level::Read,
            _ => Level::Write,
        }
    }

    pub fn set_level(&self, level: Level) {
        self.level.store(level as u8, SeqCst);
    }

    pub fn looked(&self, session: Option<&Arc<Session>>) {
        self.looks.fetch_add(1, SeqCst);
        *lock(&self.session) = session.map(Arc::downgrade).unwrap_or_default();
    }

    pub fn paused(&self) -> bool {
        self.paused.load(SeqCst)
    }

    pub fn agents(&self) -> usize {
        lock(&self.agents).len()
    }
}

/// What the window lends for one call.
#[derive(Default)]
pub(crate) struct Lent {
    pub session: Option<Arc<Session>>,
    pub table: Option<Table>,
    pub results: Option<Arc<Snapshot>>,
    pub earlier: Option<Arc<Snapshot>>,
    pub symbols: BTreeMap<String, u64>,
    /// Keys of entries with an active script.
    pub active: Vec<usize>,
    /// Values of frozen entries by key.
    pub frozen: BTreeMap<usize, String>,
    /// Why freezing an entry fails, by key.
    pub frozen_errors: BTreeMap<usize, String>,
    /// Output of scripts that this agent has not got yet.
    pub messages: Vec<String>,
    /// Lines of output up to now, for the next call.
    pub seen: u64,
    /// Memory that the window allows for a scan.
    pub limit_mib: usize,
}

/// A script was switched.
pub(crate) struct Switched {
    pub active: Vec<usize>,
    pub messages: Vec<String>,
    pub seen: u64,
}

/// How a scan was made, to show it like one of the user.
pub(crate) struct Found {
    pub results: Arc<Snapshot>,
    pub first: bool,
    pub filter: String,
    pub low: String,
    pub high: String,
    pub duration: Duration,
}

pub(crate) enum What {
    Begin {
        tool: &'static str,
        effect: Effect,
        seen: u64,
    },
    Found(Found),
    UndoScan,
    /// The table as XML before the change, and with it.
    Table(String, Box<Table>),
    Open(PathBuf),
    Save(PathBuf),
    /// Activate or deactivate the entry with this key.
    Switch {
        key: usize,
        enable: bool,
        force: bool,
        seen: u64,
    },
    Freeze {
        key: usize,
        value: String,
    },
    Unfreeze(Option<usize>),
    End {
        effect: Effect,
    },
}

impl What {
    /// What the user must have allowed for this.
    pub fn effect(&self) -> Option<Effect> {
        match self {
            Self::Begin { effect, .. } => Some(*effect),
            Self::Found(_) | Self::UndoScan => Some(Effect::Read),
            Self::Table(..) | Self::Open(_) | Self::Save(_) => Some(Effect::Table),
            Self::Switch { .. } | Self::Freeze { .. } | Self::Unfreeze(_) => Some(Effect::Game),
            Self::End { .. } => None,
        }
    }
}

pub(crate) enum Answer {
    Lent(Box<Lent>),
    Done,
    /// A table was opened. Holds the number of its entries.
    Opened(usize),
    Switched(Switched),
}

pub(crate) struct Ask {
    pub what: What,
    pub reply: mpsc::Sender<Result<Answer>>,
    /// Nobody waits for the answer any more.
    pub given_up: Arc<AtomicBool>,
}

/// The window as the server of one agent sees it.
#[derive(Clone)]
pub(crate) struct Host {
    asks: mpsc::Sender<Ask>,
    link: Arc<Link>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Host {
    fn ask(&self, what: What) -> Result<Answer> {
        let (reply, answer) = mpsc::channel();
        let given_up = Arc::new(AtomicBool::new(false));
        let ask = Ask {
            what,
            reply,
            given_up: given_up.clone(),
        };
        let closed =
            || anyhow!("Cheat Star's window was closed, or the user has stopped the agent");
        self.asks.send(ask).map_err(|_| closed())?;
        let mut looks = self.link.looks.load(SeqCst);
        let mut seen = Instant::now();
        loop {
            (self.wake)();
            match answer.recv_timeout(Duration::from_millis(200)) {
                Ok(answer) => return answer,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(closed()),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            let now = self.link.looks.load(SeqCst);
            if now != looks {
                (looks, seen) = (now, Instant::now());
            } else if seen.elapsed() > PATIENCE {
                given_up.store(true, SeqCst);
                bail!(
                    "Cheat Star's window does not respond. Ask the user to bring it to the front, then try again"
                );
            }
        }
    }

    pub(super) fn allows_debugger(&self) -> Result<()> {
        self.link.allows(Effect::Game)
    }

    pub(super) fn show_paused(&self, paused: bool) {
        self.link.paused.store(paused, SeqCst);
        (self.wake)();
    }

    /// Without waiting for an answer.
    fn tell(&self, what: What) {
        let (reply, _) = mpsc::channel();
        let given_up = Arc::default();
        let ask = Ask {
            what,
            reply,
            given_up,
        };
        if self.asks.send(ask).is_ok() {
            (self.wake)();
        }
    }

    pub fn change(&self, what: What) -> Result<()> {
        self.ask(what).map(drop)
    }

    pub fn open(&self, path: PathBuf) -> Result<usize> {
        match self.ask(What::Open(path))? {
            Answer::Opened(entries) => Ok(entries),
            _ => bail!("Unexpected answer of the window"),
        }
    }

    pub fn switch(&self, key: usize, enable: bool, force: bool, seen: u64) -> Result<Switched> {
        let what = What::Switch {
            key,
            enable,
            force,
            seen,
        };
        match self.ask(what)? {
            Answer::Switched(done) => Ok(done),
            _ => bail!("Unexpected answer of the window"),
        }
    }
}

impl Server {
    /// Run one tool on what is open in the window.
    fn call_in_window(&mut self, host: &Host, name: &str, arguments: &Value) -> Result<Value> {
        let all = definitions();
        let tool = all.iter().find(|t| t.name == name);
        let tool = tool.with_context(|| format!("Unknown tool: {name}"))?;
        let link = host.link.clone();
        let _turn = lock(&link.turn);
        link.allows(tool.effect)?;
        let call = serde_json::from_value(json!({"name":name,"arguments":arguments}))?;
        let begin = What::Begin {
            tool: tool.name,
            effect: tool.effect,
            seen: self.seen,
        };
        // Stop also ends searches from now on.
        *lock(&link.progress) = self.progress.clone();
        let lent = match host.ask(begin) {
            Ok(Answer::Lent(lent)) => lent,
            other => {
                // The window may already show the tool as running.
                host.tell(What::End {
                    effect: tool.effect,
                });
                other?;
                bail!("Unexpected answer of the window");
            }
        };
        // The user may have changed their mind in the meantime.
        let done = link.allows(tool.effect).and_then(|()| {
            ensure!(!self.progress.cancelled(), "Cancelled");
            self.borrow(*lent, tool.effect, |server| server.call(call))
        });
        let ended = host.change(What::End {
            effect: tool.effect,
        });
        let answer = done?;
        ended?;
        Ok(answer)
    }

    fn borrow(
        &mut self,
        lent: Lent,
        effect: Effect,
        call: impl FnOnce(&mut Self) -> Result<Value>,
    ) -> Result<Value> {
        let now = lent
            .session
            .as_ref()
            .map(Arc::downgrade)
            .unwrap_or_default();
        let same = self.last_game.ptr_eq(&now);
        if !same {
            self.stop_watching();
            self.state.matches = None;
            self.last_game = now;
        }
        let game = |session| Target::Linux {
            session,
            launched: None,
        };
        self.state.target = lent.session.map(game);
        self.state.table = lent.table;
        self.state.snapshot = lent.results;
        self.state.symbols = lent.symbols;
        self.state.allow_write = effect == Effect::Game;
        self.earlier = lent.earlier;
        self.live.set_active(lent.active);
        self.frozen = lent.frozen;
        self.frozen_errors = lent.frozen_errors;
        self.messages.extend(lent.messages);
        let surplus = self.messages.len().saturating_sub(MAX_ROWS);
        self.messages.drain(..surplus);
        self.seen = lent.seen;
        self.limit_mib = self.limit_mib.max(lent.limit_mib);
        let before = match (&self.state.table, effect) {
            (Some(table), Effect::Table) => table.to_xml()?,
            _ => String::new(),
        };
        let mut done = call(self);
        if done.is_ok()
            && effect == Effect::Table
            && let Some(table) = self.state.table.take()
            && table.to_xml()? != before
            && let Some(host) = &self.host
            && let Err(err) = host.change(What::Table(before, Box::new(table)))
        {
            done = Err(err);
        }
        // Keep only what a watch or the debugger needs, so that the window can let go of the game.
        self.state.table = None;
        self.state.snapshot = None;
        self.earlier = None;
        if self.state.watcher.is_none()
            && self.state.insn_watcher.is_none()
            && self.debugging.is_none()
        {
            self.state.target = None;
        }
        done
    }

    pub(super) fn stop_watching(&mut self) {
        self.debugging = None;
        if let Some(mut watcher) = self.state.watcher.take() {
            let _ = watcher.stop();
        }
        if let Some(mut watcher) = self.state.insn_watcher.take() {
            let _ = watcher.stop();
        }
    }

    /// Serve one agent until it leaves or the user switches agents off.
    fn serve_window(&mut self, stream: UnixStream, host: &Host) -> Result<()> {
        let mut out = stream.try_clone()?;
        let (send, calls) = mpsc::channel();
        thread::Builder::new()
            .name("agent calls".into())
            .spawn(move || read_calls(stream, &send))?;
        loop {
            // Wake up now and then to see whether the game is still open.
            let (call, progress) = match calls.recv_timeout(Duration::from_millis(500)) {
                Ok(next) => next,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    self.leave_closed_game(host);
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            };
            self.progress = progress;
            let name = call["name"].as_str().unwrap_or_default();
            let (text, failed) = match self.call_in_window(host, name, &call["arguments"]) {
                Ok(value) => (value.to_string(), false),
                Err(err) => (format!("{err:#}"), true),
            };
            writeln!(out, "{}", json!({"text":text,"failed":failed}))?;
        }
    }

    fn leave_closed_game(&mut self, host: &Host) {
        // The user may have taken the permission back.
        if self.debugging.is_some() && host.allows_debugger().is_err() {
            self.debugging = None;
        }
        if let Some(Target::Linux { session, .. }) = &self.state.target
            && !lock(&host.link.session).ptr_eq(&Arc::downgrade(session))
        {
            self.stop_watching();
            self.state.target = None;
            self.state.matches = None;
        }
    }
}

/// Pass on the calls of an agent. Cancels the last one if the agent asks for
/// it or leaves.
fn read_calls(stream: UnixStream, calls: &mpsc::Sender<(Value, Arc<Progress>)>) {
    let mut input = BufReader::new(stream);
    let mut last = Arc::<Progress>::default();
    // The other side has limited the message, which is inside another here.
    while let Ok(Some(Some(line))) = read_line(&mut input, 2 * MAX_MESSAGE) {
        let Ok(message) = serde_json::from_slice::<Value>(&line) else {
            break;
        };
        if message["cancel"] == true {
            last.cancel();
            continue;
        }
        last = Arc::default();
        if calls.send((message, last.clone())).is_err() {
            break;
        }
    }
    last.cancel();
}

/// Both sides of the socket must belong to the same user.
fn same_user(stream: &UnixStream) -> bool {
    socket_peercred(stream).is_ok_and(|peer| peer.uid == rustix::process::getuid())
}

/// Accepts agents while it exists.
pub(crate) struct Listener {
    path: PathBuf,
    link: Arc<Link>,
    closed: Arc<AtomicBool>,
}

impl Listener {
    pub fn start(
        path: PathBuf,
        link: Arc<Link>,
        asks: mpsc::Sender<Ask>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        // A window that crashed leaves its socket behind.
        if UnixStream::connect(&path).is_ok() {
            bail!("Agents already use another window of Cheat Star");
        }
        let _ = std::fs::remove_file(&path);
        let socket = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, Permissions::from_mode(0o600))?;
        let closed = Arc::new(AtomicBool::new(false));
        let host = Host {
            asks,
            link: link.clone(),
            wake: Arc::new(wake),
        };
        let stop = closed.clone();
        thread::Builder::new()
            .name("agents".into())
            .spawn(move || {
                for stream in socket.incoming() {
                    if stop.load(SeqCst) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    accept(stream, host.clone(), &stop);
                }
            })?;
        Ok(Self { path, link, closed })
    }
}

fn accept(stream: UnixStream, host: Host, closed: &AtomicBool) {
    if !same_user(&stream) {
        return;
    }
    let Ok(copy) = stream.try_clone() else { return };
    let number = host.link.accepted.fetch_add(1, SeqCst);
    let link = host.link.clone();
    let guard = {
        let mut agents = lock(&link.agents);
        // The listener sets this before it closes the connections in the list.
        if closed.load(SeqCst) {
            return;
        }
        if agents.len() >= MAX_AGENTS {
            drop(agents);
            refuse(stream);
            return;
        }
        agents.push((number, copy));
        Serving::new(host, number)
    };
    let serve = move || {
        let host = guard.host.clone();
        let mut server = Server::new(Vec::new(), Some(host.clone()));
        if let Err(err) = server.serve_window(stream, &host) {
            eprintln!("Agent: {err:#}");
        }
        server.stop_watching();
    };
    // Without a thread, the guard ends the connection.
    let _ = thread::Builder::new().name("agent".into()).spawn(serve);
}

/// Tell one agent too many why it cannot work here, without waiting for its
/// call. The line fits into the empty buffer of the connection.
fn refuse(mut stream: UnixStream) {
    let text = format!(
        "{MAX_AGENTS} agents are already connected to Cheat Star's window. Try again when one of them has finished"
    );
    let answer = json!({"text":text,"failed":true,"refused":true});
    let _ = writeln!(stream, "{answer}");
}

/// Counts a connection for as long as its thread runs, also if it panics.
struct Serving {
    host: Host,
    number: u64,
}

impl Serving {
    fn new(host: Host, number: u64) -> Self {
        host.link.serving.fetch_add(1, SeqCst);
        (host.wake)();
        Self { host, number }
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        // The last copies of the connection close it.
        lock(&self.host.link.agents).retain(|(n, stream)| {
            if *n == self.number {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            *n != self.number
        });
        self.host.link.serving.fetch_sub(1, SeqCst);
        (self.host.wake)();
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.link.set_level(Level::Off);
        self.closed.store(true, SeqCst);
        lock(&self.link.progress).cancel();
        for (_, agent) in lock(&self.link.agents).drain(..) {
            let _ = agent.shutdown(std::net::Shutdown::Both);
        }
        // Wake the thread that waits for agents.
        let _ = UnixStream::connect(&self.path);
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Reaches a call that the window runs for `--mcp`.
#[derive(Default)]
pub(crate) struct Passing(Mutex<Option<UnixStream>>);

impl Passing {
    pub fn cancel(&self) {
        if let Some(window) = &mut *lock(&self.0) {
            let _ = writeln!(window, "{}", json!({"cancel":true}));
        }
    }

    pub fn close(&self) {
        if let Some(window) = &*lock(&self.0) {
            let _ = window.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// The side of `--mcp`: hands calls to the window, if one accepts them.
#[derive(Default)]
pub(crate) struct Front {
    pub passing: Arc<Passing>,
    /// Another place than usual, for tests.
    pub at: Option<PathBuf>,
    window: Option<BufReader<UnixStream>>,
    /// A window was used before, so never go on without it.
    joined: bool,
}

impl Front {
    /// `None` if this process has to do the work itself.
    pub fn call(
        &mut self,
        may_join: bool,
        name: &str,
        arguments: &Value,
        progress: &Progress,
    ) -> Option<(String, bool)> {
        if self.window.is_none() && (may_join || self.joined) {
            let path = self.at.clone().map_or_else(socket, Ok);
            let stream = path.and_then(|path| Ok(UnixStream::connect(path)?));
            let stream = stream.ok().filter(same_user);
            self.window = stream.map(BufReader::new);
            self.joined |= self.window.is_some();
        }
        let Some(window) = &mut self.window else {
            return self.joined.then(|| {
                (
                    "The user has closed Cheat Star's window or switched agents off there. Ask them to switch AI on in the window again".into(),
                    true,
                )
            });
        };
        let answer = pass_on(window, name, arguments, &self.passing, progress);
        *lock(&self.passing.0) = None;
        if !matches!(answer, Ok((_, _, false))) {
            // The next call connects again.
            self.window = None;
        }
        Some(answer.map_or_else(|_| {
            (
                "The connection to Cheat Star's window has ended: it was closed, or the user has stopped the agent".into(),
                true,
            )
        }, |(text, failed, _)| (text, failed)))
    }
}

/// Returns the text, whether the call failed, and whether the window has
/// refused the connection.
fn pass_on(
    window: &mut BufReader<UnixStream>,
    name: &str,
    arguments: &Value,
    passing: &Passing,
    progress: &Progress,
) -> Result<(String, bool, bool)> {
    let mut arguments = arguments.clone();
    // The window runs in another folder.
    for key in ["path", "before", "after", "program"] {
        if let Some(path) = arguments[key].as_str().map(std::path::absolute) {
            arguments[key] = json!(path?);
        }
    }
    // If the window has refused the connection, this fails, but the reason can
    // still be read.
    let _ = writeln!(
        window.get_mut(),
        "{}",
        json!({"name":name,"arguments":arguments})
    );
    *lock(&passing.0) = Some(window.get_ref().try_clone()?);
    // It may have been cancelled before it could be reached.
    if progress.cancelled() {
        passing.cancel();
    }
    let mut line = String::new();
    ensure!(window.read_line(&mut line)? > 0, "Closed");
    let answer: Value = serde_json::from_str(&line)?;
    let text = answer["text"].as_str().context("Missing text")?;
    let refused = answer["refused"] == true;
    Ok((text.into(), answer["failed"] == true, refused))
}

/// The filter of a scan in words that the window understands.
pub(super) fn found(
    results: Arc<Snapshot>,
    first: bool,
    terms: (String, Option<String>, Option<String>),
    started: Instant,
) -> Found {
    let (filter, low, high) = terms;
    Found {
        results,
        first,
        filter,
        low: low.unwrap_or_default(),
        high: high.unwrap_or_default(),
        duration: started.elapsed(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_is_accepted_after_the_listener_has_closed() {
        let (asks, _asked) = mpsc::channel();
        let link = Arc::<Link>::default();
        let host = Host {
            asks,
            link: link.clone(),
            wake: Arc::new(|| {}),
        };
        let connect = |closed| {
            let (agent, window) = UnixStream::pair().unwrap();
            accept(window, host.clone(), &AtomicBool::new(closed));
            agent
        };
        let agent = connect(false);
        assert_eq!(link.serving(), 1);
        drop(agent);
        while link.serving() > 0 {
            thread::sleep(Duration::from_millis(5));
        }
        let mut late = connect(true);
        assert_eq!(link.serving(), 0);
        assert!(lock(&link.agents).is_empty());
        let mut nothing = String::new();
        assert_eq!(
            std::io::Read::read_to_string(&mut late, &mut nothing).unwrap(),
            0
        );
    }
}
