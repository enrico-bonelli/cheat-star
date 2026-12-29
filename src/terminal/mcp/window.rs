//! Lets agents work in the open window of Cheat Star instead of on their own.
//!
//! The window listens on a socket that only its user can open. `--mcp` passes
//! each tool call on, one JSON object per line, and gets one line back. For
//! every call the server borrows the game, the table and the results from the
//! window, and hands changes back for the window to make.
#![cfg_attr(not(feature = "gui"), allow(dead_code))]
use super::{Effect, MAX_MESSAGE, Server, State, Target, definitions, live::Live};
use anyhow::{Context, Result, anyhow, bail, ensure};
use cheat_star::{
    Table,
    scan::{Progress, Session, Snapshot},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::Permissions,
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::SeqCst},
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
    /// Connections with a number of their own.
    agents: Mutex<Vec<(u64, UnixStream)>>,
    accepted: AtomicU64,
}

impl Link {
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
    /// New output of scripts.
    pub messages: Vec<String>,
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

pub(crate) enum Answer {
    Lent(Box<Lent>),
    /// The change was made. Holds new output of scripts.
    Done(Vec<String>),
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

    pub fn change(&self, what: What) -> Result<Vec<String>> {
        match self.ask(what)? {
            Answer::Done(messages) => Ok(messages),
            Answer::Lent(_) => bail!("Unexpected answer of the window"),
        }
    }
}

impl Server {
    fn in_window(host: Host) -> Self {
        Self {
            state: State::default(),
            live: Live::default(),
            earlier: None,
            saved: None,
            allowed: Vec::new(),
            handshake: false,
            host: Some(host),
            frozen: BTreeMap::new(),
            messages: Vec::new(),
            progress: Arc::default(),
            front: Front::default(),
            last_game: Weak::new(),
        }
    }

    /// Run one tool on what is open in the window.
    fn call_in_window(&mut self, host: &Host, name: &str, arguments: &Value) -> Result<Value> {
        let all = definitions();
        let tool = all.iter().find(|t| t.name == name);
        let tool = tool.with_context(|| format!("Unknown tool: {name}"))?;
        let link = host.link.clone();
        let _turn = lock(&link.turn);
        let level = link.level();
        ensure!(level != Level::Off, "The user has switched the agent off");
        ensure!(
            level == Level::Write || tool.effect != Effect::Game,
            "{name} changes the game. Only the user can allow this, by choosing “Can change the game” under AI in Cheat Star's window"
        );
        let call = serde_json::from_value(json!({"name":name,"arguments":arguments}))?;
        let begin = What::Begin {
            tool: tool.name,
            effect: tool.effect,
        };
        let Answer::Lent(lent) = host.ask(begin)? else {
            bail!("Unexpected answer of the window");
        };
        self.progress = Arc::default();
        *lock(&link.progress) = self.progress.clone();
        // The user may have pressed Stop in the meantime.
        if link.level() == Level::Off {
            self.progress.cancel();
        }
        let done = self.borrow(*lent, tool.effect, |server| server.call(call));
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
        self.messages = lent.messages;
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
        // Keep only what a watch needs, so that the window can let go of the game.
        self.state.table = None;
        self.state.snapshot = None;
        self.earlier = None;
        if self.state.watcher.is_none() && self.state.insn_watcher.is_none() {
            self.state.target = None;
        }
        done
    }

    fn stop_watching(&mut self) {
        if let Some(mut watcher) = self.state.watcher.take() {
            let _ = watcher.stop();
        }
        if let Some(mut watcher) = self.state.insn_watcher.take() {
            let _ = watcher.stop();
        }
    }

    /// Serve one agent until it leaves or the user switches agents off.
    fn serve_window(&mut self, stream: UnixStream, host: &Host) -> Result<()> {
        // Wake up now and then to see whether the game is still open.
        stream.set_read_timeout(Some(Duration::from_millis(500)))?;
        let mut out = stream.try_clone()?;
        let mut input = BufReader::new(stream);
        let mut line = Vec::new();
        loop {
            let left = (MAX_MESSAGE + 1).saturating_sub(line.len()) as u64;
            match input.by_ref().take(left).read_until(b'\n', &mut line) {
                Ok(_) if line.ends_with(b"\n") => {}
                Ok(_) => return Ok(()),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    self.leave_closed_game(host);
                    continue;
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
            let request: Value = serde_json::from_slice(&line)?;
            line.clear();
            let name = request["name"].as_str().unwrap_or_default();
            let (text, failed) = match self.call_in_window(host, name, &request["arguments"]) {
                Ok(value) => (value.to_string(), false),
                Err(err) => (format!("{err:#}"), true),
            };
            writeln!(out, "{}", json!({"text":text,"failed":failed}))?;
        }
    }

    fn leave_closed_game(&mut self, host: &Host) {
        if let Some(Target::Linux { session, .. }) = &self.state.target
            && !lock(&host.link.session).ptr_eq(&Arc::downgrade(session))
        {
            self.stop_watching();
            self.state.target = None;
            self.state.matches = None;
        }
    }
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
                    accept(stream, host.clone());
                }
            })?;
        Ok(Self { path, link, closed })
    }
}

fn accept(stream: UnixStream, host: Host) {
    let Ok(copy) = stream.try_clone() else { return };
    let number = host.link.accepted.fetch_add(1, SeqCst);
    {
        let mut agents = lock(&host.link.agents);
        if agents.len() >= MAX_AGENTS {
            return;
        }
        agents.push((number, copy));
    }
    let link = host.link.clone();
    let wake = host.wake.clone();
    let serve = move || {
        let mut server = Server::in_window(host.clone());
        if let Err(err) = server.serve_window(stream, &host) {
            eprintln!("Agent: {err:#}");
        }
        server.stop_watching();
        // The last copies of the connection close it.
        lock(&host.link.agents).retain(|(n, _)| *n != number);
        (host.wake)();
    };
    if thread::Builder::new()
        .name("agent".into())
        .spawn(serve)
        .is_err()
    {
        lock(&link.agents).retain(|(n, _)| *n != number);
    }
    wake();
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

/// The side of `--mcp`: hands calls to the window, if one accepts them.
#[derive(Default)]
pub(super) struct Front {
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
    ) -> Option<(String, bool)> {
        if self.window.is_none() && (may_join || self.joined) {
            let stream = socket().and_then(|path| Ok(UnixStream::connect(path)?));
            self.window = stream.ok().map(BufReader::new);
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
        let answer = pass_on(window, name, arguments);
        Some(answer.unwrap_or_else(|_| {
            self.window = None;
            (
                "The connection to Cheat Star's window has ended: it was closed, or the user has stopped the agent".into(),
                true,
            )
        }))
    }
}

fn pass_on(
    window: &mut BufReader<UnixStream>,
    name: &str,
    arguments: &Value,
) -> Result<(String, bool)> {
    let mut arguments = arguments.clone();
    // The window runs in another folder.
    for key in ["path", "before", "after", "program"] {
        if let Some(path) = arguments[key].as_str().map(std::path::absolute) {
            arguments[key] = json!(path?);
        }
    }
    writeln!(
        window.get_mut(),
        "{}",
        json!({"name":name,"arguments":arguments})
    )?;
    let mut line = String::new();
    ensure!(window.read_line(&mut line)? > 0, "Closed");
    let answer: Value = serde_json::from_str(&line)?;
    let text = answer["text"].as_str().context("Missing text")?;
    Ok((text.into(), answer["failed"] == true))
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
