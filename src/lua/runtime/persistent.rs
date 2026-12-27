//! Persistent live Lua 5.3 VM with real-time timer pumping and a UI-agnostic
//! interactive dialog/clipboard bridge.
use super::{
    Backend, Fatal, FormHost, MAX_SYMBOLS, WriteReport, check_fatal, clock, compile, environment,
    forms,
    host::{HostContext, install_common_host},
    lookup, lua_error_is_read_only,
    profile::{HostApi, LuaProfile, LuaProfiles, NativeProfile, ThreadCpu, ms},
    records, vm,
};
use crate::{
    Table,
    compat::{Phase, Script},
    scan::{Offline, Progress, Session as LiveSession, WritePolicy},
};
use anyhow::{Context, Result, anyhow, ensure};
use mlua::{Error, HookTriggers, VmState};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::*},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// UI-agnostic interactive prompt requested by a live Lua script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiPrompt {
    InputQuery {
        caption: String,
        prompt: String,
        default_value: String,
    },
    MessageDialog {
        title: String,
        message: String,
        kind: u32,
        buttons: Vec<String>,
    },
    SelectionList {
        title: String,
        caption: String,
        items: Vec<String>,
    },
    ReadClipboard,
    WriteClipboard(String),
}

/// Answer delivered back to the waiting Lua VM for a [`UiPrompt`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiAnswer {
    Input(Option<String>),
    Message(Option<String>),
    Selection(Option<usize>),
    Clipboard(String),
    Ack,
}

/// UI-agnostic bridge implemented by frontends (desktop GUI, CLI, or tests).
pub trait UiBridge: Send + Sync + 'static {
    /// Deliver `prompt` and wait for a response. Returning `None` cancels.
    fn prompt(&self, prompt: UiPrompt) -> Option<UiAnswer>;

    /// Only interactive frontends that ask for explicit paste confirmation
    /// should pause the watchdog for a clipboard read.
    fn confirms_clipboard_reads(&self) -> bool {
        false
    }

    /// Unblock any in-flight `prompt()` call immediately (called on VM shutdown).
    fn cancel(&self) {}

    /// Where to show windows created by the script, if the frontend can.
    fn forms(&self) -> Option<Arc<FormHost>> {
        None
    }
}

/// Closure adapter for [`UiBridge`], convenient in tests and custom hosts.
pub struct FnUiBridge<F>(pub F);

impl<F> UiBridge for FnUiBridge<F>
where
    F: Fn(UiPrompt) -> Option<UiAnswer> + Send + Sync + 'static,
{
    fn prompt(&self, prompt: UiPrompt) -> Option<UiAnswer> {
        (self.0)(prompt)
    }
}

#[derive(Debug)]
enum ReplyState {
    Pending,
    Answered(UiAnswer),
    Cancelled,
}

struct ReplySlot {
    state: Mutex<ReplyState>,
    cv: Condvar,
}

impl ReplySlot {
    fn pending() -> Self {
        Self {
            state: Mutex::new(ReplyState::Pending),
            cv: Condvar::new(),
        }
    }

    fn complete(&self, next: ReplyState) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*guard, ReplyState::Pending) {
            *guard = next;
            self.cv.notify_all();
        }
    }

    fn wait(&self) -> Option<UiAnswer> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while matches!(*guard, ReplyState::Pending) {
            guard = self.cv.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        match std::mem::replace(&mut *guard, ReplyState::Cancelled) {
            ReplyState::Answered(ans) => Some(ans),
            ReplyState::Cancelled | ReplyState::Pending => None,
        }
    }
}

/// One pending UI request received on the frontend side of [`ui_channel`].
/// Dropping a [`UiRequest`] without answering automatically cancels it.
pub struct UiRequest {
    pub prompt: UiPrompt,
    slot: Arc<ReplySlot>,
}

impl UiRequest {
    pub fn answer(self, answer: UiAnswer) {
        self.slot.complete(ReplyState::Answered(answer));
    }

    pub fn cancel(self) {
        self.slot.complete(ReplyState::Cancelled);
    }
}

impl Drop for UiRequest {
    fn drop(&mut self) {
        self.slot.complete(ReplyState::Cancelled);
    }
}

struct SharedChannelState {
    closed: AtomicBool,
    active_slot: Mutex<Option<Arc<ReplySlot>>>,
}

impl SharedChannelState {
    fn close_and_cancel(&self) {
        self.closed.store(true, SeqCst);
        let slot = self
            .active_slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(slot) = slot {
            slot.complete(ReplyState::Cancelled);
        }
    }
}

/// Channel-backed [`UiBridge`] that sends prompts to a frontend receiver and
/// unblocks instantaneously on answer, receiver drop, or [`UiBridge::cancel`].
pub struct UiChannelBridge {
    tx: Mutex<mpsc::Sender<UiRequest>>,
    shared: Arc<SharedChannelState>,
    on_prompt: Option<Box<dyn Fn() + Send + Sync>>,
    confirm_reads: bool,
    forms: Arc<FormHost>,
}

impl UiChannelBridge {
    pub fn with_clipboard_confirmation(mut self) -> Self {
        self.confirm_reads = true;
        self
    }
}

impl UiBridge for UiChannelBridge {
    fn confirms_clipboard_reads(&self) -> bool {
        self.confirm_reads
    }

    fn prompt(&self, prompt: UiPrompt) -> Option<UiAnswer> {
        let slot = Arc::new(ReplySlot::pending());
        {
            let mut active = self
                .shared
                .active_slot
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if self.shared.closed.load(SeqCst) {
                return None;
            }
            *active = Some(Arc::clone(&slot));
        }
        let sent = self
            .tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(UiRequest {
                prompt,
                slot: Arc::clone(&slot),
            })
            .is_ok();
        if !sent {
            let mut active = self
                .shared
                .active_slot
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *active = None;
            return None;
        }
        if let Some(cb) = &self.on_prompt {
            cb();
        }
        let answer = slot.wait();
        let mut active = self
            .shared
            .active_slot
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if active.as_ref().is_some_and(|s| Arc::ptr_eq(s, &slot)) {
            *active = None;
        }
        answer
    }

    fn cancel(&self) {
        self.shared.close_and_cancel();
    }

    fn forms(&self) -> Option<Arc<FormHost>> {
        Some(Arc::clone(&self.forms))
    }
}

/// Frontend receiver half of [`ui_channel`]. Dropping it cancels any pending prompt.
pub struct UiPromptReceiver {
    rx: mpsc::Receiver<UiRequest>,
    shared: Arc<SharedChannelState>,
    forms: Arc<FormHost>,
}

impl UiPromptReceiver {
    /// Windows of the script at the other end.
    pub fn forms(&self) -> &Arc<FormHost> {
        &self.forms
    }

    pub fn try_recv(&self) -> std::result::Result<UiRequest, mpsc::TryRecvError> {
        self.rx.try_recv()
    }

    pub fn recv_timeout(
        &self,
        timeout: Duration,
    ) -> std::result::Result<UiRequest, mpsc::RecvTimeoutError> {
        self.rx.recv_timeout(timeout)
    }

    pub fn cancel_all(&self) {
        self.shared.close_and_cancel();
        while self.rx.try_recv().is_ok() {}
    }
}

impl Drop for UiPromptReceiver {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

/// Create a paired channel [`UiBridge`] and frontend [`UiPromptReceiver`].
pub fn ui_channel(
    on_prompt: Option<Box<dyn Fn() + Send + Sync>>,
) -> (UiChannelBridge, UiPromptReceiver) {
    let (tx, rx) = mpsc::channel();
    let forms = Arc::new(FormHost::default());
    let shared = Arc::new(SharedChannelState {
        closed: AtomicBool::new(false),
        active_slot: Mutex::new(None),
    });
    (
        UiChannelBridge {
            tx: Mutex::new(tx),
            shared: Arc::clone(&shared),
            on_prompt,
            confirm_reads: false,
            forms: Arc::clone(&forms),
        },
        UiPromptReceiver { rx, shared, forms },
    )
}

/// Outcome of executing a single table entry (`[ENABLE]` or `[DISABLE]`) on a [`PersistentLiveLua`].
#[derive(Clone, Debug, Default)]
pub struct LiveStepReport {
    pub symbols: BTreeMap<String, u64>,
    pub output: Vec<String>,
    pub active_timers: usize,
    pub error: Option<String>,
}

/// Outcome of pulsing real-time timers on a [`PersistentLiveLua`].
#[derive(Clone, Debug, Default)]
pub struct LivePulseReport {
    pub fired: usize,
    pub output: Vec<String>,
    pub errors: Vec<String>,
    pub active_timers: usize,
    /// Updated symbol table when at least one timer fired during this pulse.
    pub symbols: Option<BTreeMap<String, u64>>,
}

const MAX_LIVE_PROMPTS_PER_CMD: usize = 64;
const HOOK_INTERVAL: u32 = 1000;
/// A scan of a big game can hand a script tens of thousands of candidates.
/// The time limit is what stops a script that hangs.
pub(super) const HOOK_BUDGET: u32 = 100_000;
/// Memory searches do not count towards the time limit up to this total.
const SEARCH_ALLOWANCE: Duration = Duration::from_secs(60);
/// How often the texts of `OnGetDisplayValue` are asked for.
const DISPLAY_INTERVAL: Duration = Duration::from_millis(500);
/// Longest time these callbacks may take together.
const DISPLAY_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_DISPLAY_CHARS: usize = 256;
/// Time allowed after a failed command to undo what it had already enabled.
const RECOVERY_TIMEOUT: Duration = Duration::from_secs(2);
/// How long shutdown waits for the worker. The caller may be the GUI thread.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// Join `handle`, or leave the thread to finish alone once the grace expires.
/// It still owns the backend and restores the target when it returns.
fn join_within(handle: JoinHandle<()>, grace: Duration) -> bool {
    let start = Instant::now();
    while !handle.is_finished() {
        if start.elapsed() >= grace {
            return false;
        }
        thread::sleep(Duration::from_millis(1));
    }
    let _ = handle.join();
    true
}

struct RunCounters {
    remaining: Cell<u32>,
    native: NativeProfile,
    profiles: LuaProfiles,
    sleep: Cell<(u64, Duration)>,
}

impl RunCounters {
    fn new(profiles: LuaProfiles) -> Self {
        Self {
            profiles,
            remaining: Cell::new(HOOK_BUDGET),
            native: NativeProfile::default(),
            sleep: Cell::default(),
        }
    }

    fn reset(&self) {
        self.remaining.set(HOOK_BUDGET);
        self.native.reset();
        self.sleep.set((0, Duration::ZERO));
    }
}

// Use the watchdog's start instant and mark the handoff to Lua before calling it.
struct RunTiming<'a> {
    start: Instant,
    timeout: Duration,
    preparation: Duration,
    cpu_start: Option<ThreadCpu>,
    counters: &'a RunCounters,
}

impl<'a> RunTiming<'a> {
    fn enter(start: Instant, timeout: Duration, counters: &'a RunCounters) -> Self {
        Self {
            start,
            timeout,
            preparation: start.elapsed(),
            cpu_start: ThreadCpu::now(),
            counters,
        }
    }

    fn finish(
        self,
        phase: impl std::fmt::Display,
        progress: &Progress,
        reason: Option<&Fatal>,
        failed: bool,
    ) -> Arc<LuaProfile> {
        let cpu = self.cpu_start.and_then(ThreadCpu::elapsed);
        let split = cpu.and_then(|c| c.split);
        let elapsed = self.start.elapsed();
        let paused = progress
            .deadline()
            .map(|end| {
                end.saturating_duration_since(self.start)
                    .saturating_sub(self.timeout)
            })
            .unwrap_or_default();
        let search = progress.searched().min(paused);
        let wall = elapsed.saturating_sub(self.preparation);
        let (sleep_calls, sleep) = self.counters.sleep.get();
        let outcome = match reason {
            Some(Fatal::WallTime) => "timeout",
            Some(Fatal::InstructionLimit) => "instruction_limit",
            Some(Fatal::Cancelled) => "cancelled",
            Some(Fatal::PartialWrite { .. }) => "partial_write",
            None if failed => "error",
            None => "ok",
        };
        self.counters.profiles.push(LuaProfile {
            phase: phase.to_string(),
            outcome,
            elapsed_ms: ms(elapsed),
            timeout_ms: ms(self.timeout),
            execution_wall_ms: ms(wall),
            execution_cpu_ms: cpu.map(|c| ms(c.total)),
            execution_cpu_user_ms: split.map(|c| ms(c.user)),
            execution_cpu_kernel_ms: split.map(|c| ms(c.kernel)),
            preparation_ms: ms(self.preparation),
            ui_wait_ms: ms(paused.saturating_sub(search)),
            search_ms: ms(search),
            sleep_calls,
            sleep_ms: ms(sleep),
            estimated_instructions: (HOOK_BUDGET - self.counters.remaining.get()) * HOOK_INTERVAL,
            apis: self.counters.native.rows(wall),
        })
    }
}

impl LuaProfile {
    fn describe(&self, reason: &Fatal) -> String {
        let phase = &self.phase;
        let calls = self.sleep_calls;
        let instructions = self.estimated_instructions;
        let estimate = if instructions == 0 {
            format!("<{HOOK_INTERVAL}")
        } else {
            format!("~{instructions}")
        };
        let mut text = format!(
            "{} · {phase} · elapsed {} ms · limit {} ms",
            reason.message(),
            self.elapsed_ms as u64,
            self.timeout_ms as u64
        );
        if self.ui_wait_ms > 0. {
            text.push_str(&format!(" · UI wait {} ms", self.ui_wait_ms as u64));
        }
        if self.search_ms > 0. {
            text.push_str(&format!(" · memory search {} ms", self.search_ms as u64));
        }
        if self.ui_wait_ms + self.search_ms > 0. {
            text.push_str(&format!(
                " · counted {} ms",
                (self.elapsed_ms - self.ui_wait_ms - self.search_ms) as u64
            ));
        }
        text.push_str(&format!(
            " · preparation {} ms · execution {} ms · sleep {} ms · sleep calls {calls} · instructions {estimate}",
            self.preparation_ms as u64,
            (self.execution_wall_ms - self.ui_wait_ms - self.search_ms) as u64,
            self.sleep_ms as u64,
        ));
        if matches!(reason, Fatal::InstructionLimit) {
            text.push_str(&format!(
                " · instruction limit {}",
                HOOK_BUDGET * HOOK_INTERVAL
            ));
        }
        if let Some(cpu) = self.execution_cpu_ms {
            text.push_str(&format!(" · execution CPU {cpu:.3} ms"));
        }
        if let (Some(user), Some(kernel)) =
            (self.execution_cpu_user_ms, self.execution_cpu_kernel_ms)
        {
            text.push_str(&format!(
                " · CPU user {user:.3} ms · CPU kernel {kernel:.3} ms"
            ));
        }
        text
    }
}

fn terminal_reason(fatal: &RefCell<Option<Fatal>>, progress: &Progress) -> Option<Fatal> {
    fatal
        .borrow()
        .clone()
        .or_else(|| progress.cancelled().then(|| Fatal::stop_reason(progress)))
}

type NotifyCallback = Box<dyn FnOnce() + Send>;
type WakeCallback = Box<dyn Fn() + Send>;
/// Texts that scripts show in place of a value, by original table slot.
type DisplayValues = Arc<Mutex<BTreeMap<usize, String>>>;

const MAX_AUTO_TIMER_REPORTS: usize = 64;

enum WorkerCmd {
    SetTimeout(Duration),
    EnableAutoTimers {
        interval: Duration,
        wake: WakeCallback,
    },
    ExecuteEntry {
        index: usize,
        enable: bool,
        external_symbols: BTreeMap<String, u64>,
        reply: mpsc::Sender<Result<LiveStepReport>>,
        notify: Option<NotifyCallback>,
    },
    PulseTimers {
        reply: mpsc::Sender<Result<LivePulseReport>>,
        notify: Option<NotifyCallback>,
    },
    SyncSymbols {
        symbols: BTreeMap<String, u64>,
        remove: Vec<String>,
        reply: mpsc::Sender<Result<()>>,
    },
    /// The user did something in a window of the script.
    FormEvents,
    Shutdown,
}

struct InitOutcome {
    output: Vec<String>,
    symbols: BTreeMap<String, u64>,
}

/// Thread-safe handle to a dedicated worker thread owning one persistent live
/// Lua 5.3 VM (`mlua::Lua`) and `Backend::Live` for a single `(Table, Arc<Session>)`.
pub struct PersistentLiveLua {
    cmd_tx: Mutex<Option<mpsc::Sender<WorkerCmd>>>,
    handle: Mutex<Option<JoinHandle<()>>>,
    active_timers: Arc<AtomicUsize>,
    entry_changes: Arc<Mutex<BTreeMap<usize, bool>>>,
    auto_timer_reports: Arc<Mutex<Vec<LivePulseReport>>>,
    auto_pulsing: Arc<AtomicBool>,
    display_values: DisplayValues,
    shutdown_flag: Arc<AtomicBool>,
    ui_bridge: Option<Arc<dyn UiBridge>>,
    init_output: Vec<String>,
    init_symbols: BTreeMap<String, u64>,
    profiles: LuaProfiles,
}

impl PersistentLiveLua {
    /// Start a persistent live Lua VM on worker thread `cs-lua-live-<pid>`,
    /// executing the table's `<LuaScript>` initializer tabs once.
    pub fn start(
        table: Table,
        session: Arc<LiveSession>,
        write_policy: WritePolicy,
        timeout: Duration,
        ui_bridge: Option<Arc<dyn UiBridge>>,
    ) -> Result<Self> {
        Self::start_cancellable(table, session, write_policy, timeout, ui_bridge, None)
    }

    /// Like [`PersistentLiveLua::start`], sharing an external cancellation flag
    /// so a caller can abort `<LuaScript>` initialization or in-flight work
    /// even before `start_cancellable` returns.
    pub fn start_cancellable(
        table: Table,
        session: Arc<LiveSession>,
        write_policy: WritePolicy,
        timeout: Duration,
        ui_bridge: Option<Arc<dyn UiBridge>>,
        cancel_flag: Option<Arc<AtomicBool>>,
    ) -> Result<Self> {
        Self::start_profiled(
            table,
            session,
            write_policy,
            timeout,
            ui_bridge,
            cancel_flag,
            LuaProfiles::default(),
        )
    }

    /// Retain the supplied history even if initialization returns an error.
    pub fn start_profiled(
        table: Table,
        session: Arc<LiveSession>,
        write_policy: WritePolicy,
        timeout: Duration,
        ui_bridge: Option<Arc<dyn UiBridge>>,
        cancel_flag: Option<Arc<AtomicBool>>,
        profiles: LuaProfiles,
    ) -> Result<Self> {
        let worker_profiles = profiles.clone();
        let pid = session.process().pid;
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (init_tx, init_rx) = mpsc::channel();
        let active_timers = Arc::new(AtomicUsize::new(0));
        let shutdown_flag = cancel_flag.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));

        let entry_changes = Arc::new(Mutex::new(BTreeMap::new()));
        let auto_timer_reports = Arc::new(Mutex::new(Vec::new()));
        let auto_pulsing = Arc::new(AtomicBool::new(false));
        let display_values = DisplayValues::default();
        let worker_displays = Arc::clone(&display_values);
        let worker_changes = Arc::clone(&entry_changes);
        let worker_auto_reports = Arc::clone(&auto_timer_reports);
        let worker_auto_pulsing = Arc::clone(&auto_pulsing);
        let worker_timers = Arc::clone(&active_timers);
        let worker_shutdown = Arc::clone(&shutdown_flag);
        let worker_ui = ui_bridge.clone();
        let forms = ui_bridge.as_ref().and_then(|bridge| bridge.forms());
        if let Some(forms) = &forms {
            let events = Mutex::new(cmd_tx.clone());
            forms.attach(move || {
                let events = events.lock().unwrap_or_else(|e| e.into_inner());
                let _ = events.send(WorkerCmd::FormEvents);
            });
        }

        let handle = thread::Builder::new()
            .name(format!("cs-lua-live-{pid}"))
            .spawn(move || {
                worker_main(
                    table,
                    session,
                    write_policy,
                    timeout,
                    worker_ui,
                    Arc::clone(&worker_timers),
                    worker_changes,
                    worker_auto_reports,
                    worker_auto_pulsing,
                    worker_displays,
                    worker_shutdown,
                    worker_profiles,
                    init_tx,
                    cmd_rx,
                );
                worker_timers.store(0, Relaxed);
                if let Some(forms) = forms {
                    forms.close();
                }
            })
            .context("Could not spawn persistent live Lua worker thread")?;

        // An initializer can be waiting in a UI prompt with its deadline
        // suspended. No VM handle exists yet to call begin_shutdown on.
        let init = loop {
            match init_rx.recv_timeout(Duration::from_millis(20)) {
                Ok(Ok(outcome)) => break outcome,
                Ok(Err(err)) => {
                    let _ = handle.join();
                    return Err(err);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if shutdown_flag.load(SeqCst) {
                        if let Some(bridge) = &ui_bridge {
                            bridge.cancel();
                        }
                        drop(cmd_tx);
                        join_within(handle, SHUTDOWN_GRACE);
                        // Prefer the worker's measured startup diagnostic if available.
                        if let Ok(Err(err)) = init_rx.try_recv() {
                            return Err(err);
                        }
                        return Err(anyhow!("Lua execution cancelled · initialization"));
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = handle.join();
                    return Err(anyhow!("Persistent live Lua worker exited during startup"));
                }
            }
        };

        Ok(Self {
            cmd_tx: Mutex::new(Some(cmd_tx)),
            handle: Mutex::new(Some(handle)),
            active_timers,
            entry_changes,
            auto_timer_reports,
            auto_pulsing,
            display_values,
            shutdown_flag,
            ui_bridge,
            init_output: init.output,
            init_symbols: init.symbols,
            profiles,
        })
    }

    pub fn profiles(&self) -> &LuaProfiles {
        &self.profiles
    }

    pub fn init_output(&self) -> &[String] {
        &self.init_output
    }

    pub fn init_symbols(&self) -> &BTreeMap<String, u64> {
        &self.init_symbols
    }

    /// Drain final Active values by original table slot, including changes
    /// from initialization, nested transitions, and timer callbacks.
    pub fn take_entry_changes(&self) -> BTreeMap<usize, bool> {
        std::mem::take(&mut *self.entry_changes.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Lock-free check whether any real-time timer is currently armed.
    pub fn has_active_timers(&self) -> bool {
        self.active_timers.load(Relaxed) > 0
    }

    /// Lock-free count of currently armed real-time timers.
    pub fn active_timers(&self) -> usize {
        self.active_timers.load(Relaxed)
    }

    /// Queue a timeout change without interrupting the active command.
    /// Commands already submitted keep their deadline and instruction budget.
    pub fn set_command_timeout(&self, timeout: Duration) -> Result<()> {
        ensure!(
            !timeout.is_zero() && Instant::now().checked_add(timeout).is_some(),
            "Invalid Lua command timeout"
        );
        self.send_cmd(WorkerCmd::SetTimeout(timeout))
    }

    /// Enable autonomous timer pumping directly on the VM worker thread so
    /// real-time Lua timers keep firing even when a GUI window is minimized or
    /// occluded on X11/Wayland. `wake` is called whenever a pulse produces
    /// updates so visible UIs repaint promptly.
    pub fn enable_auto_timers(
        &self,
        interval: Duration,
        wake: impl Fn() + Send + 'static,
    ) -> Result<()> {
        self.send_cmd(WorkerCmd::EnableAutoTimers {
            interval: interval.max(Duration::from_millis(5)),
            wake: Box::new(wake),
        })
    }

    /// Drain reports produced by autonomous worker-thread timer pulses.
    pub fn take_auto_timer_reports(&self) -> Vec<LivePulseReport> {
        std::mem::take(
            &mut *self
                .auto_timer_reports
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        )
    }

    /// Text that a script shows in a row through `OnGetDisplayValue`. Kept up to
    /// date while [`Self::enable_auto_timers`] is on.
    pub fn display_value(&self, index: usize) -> Option<String> {
        let texts = self.display_values.lock();
        let texts = texts.unwrap_or_else(|e| e.into_inner());
        texts.get(&index).cloned()
    }

    /// True while an autonomous timer pulse is mid-flight or has unread reports.
    pub fn auto_pulse_pending(&self) -> bool {
        self.auto_pulsing.load(SeqCst)
            || !self
                .auto_timer_reports
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
    }

    /// Execute `[ENABLE]` or `[DISABLE]` for `table.entries[index]` synchronously.
    pub fn execute_entry(
        &self,
        index: usize,
        enable: bool,
        external_symbols: &BTreeMap<String, u64>,
    ) -> Result<LiveStepReport> {
        let rx = self.submit_execute_entry(index, enable, external_symbols.clone(), None)?;
        rx.recv()
            .map_err(|_| anyhow!("Persistent live Lua worker stopped"))?
    }

    /// Non-blocking submission of `execute_entry` for GUI callers.
    pub fn submit_execute_entry(
        &self,
        index: usize,
        enable: bool,
        external_symbols: BTreeMap<String, u64>,
        notify: Option<NotifyCallback>,
    ) -> Result<mpsc::Receiver<Result<LiveStepReport>>> {
        let (reply, rx) = mpsc::channel();
        self.send_cmd(WorkerCmd::ExecuteEntry {
            index,
            enable,
            external_symbols,
            reply,
            notify,
        })?;
        Ok(rx)
    }

    /// Advance real-time clock and fire any due timers synchronously.
    pub fn pulse_timers(&self) -> Result<LivePulseReport> {
        let rx = self.try_pulse_timers(None)?;
        rx.recv()
            .map_err(|_| anyhow!("Persistent live Lua worker stopped"))?
    }

    /// Non-blocking timer pulse submission for GUI polling.
    pub fn try_pulse_timers(
        &self,
        notify: Option<NotifyCallback>,
    ) -> Result<mpsc::Receiver<Result<LivePulseReport>>> {
        let (reply, rx) = mpsc::channel();
        self.send_cmd(WorkerCmd::PulseTimers { reply, notify })?;
        Ok(rx)
    }

    /// Merge external symbol bindings (e.g. from pure-AA scripts) into the VM.
    pub fn sync_symbols(&self, symbols: &BTreeMap<String, u64>) -> Result<()> {
        self.sync_symbol_changes(symbols, &[])
    }

    /// Merge added/updated external symbols and remove any unregistered symbols.
    pub fn sync_symbol_changes(
        &self,
        symbols: &BTreeMap<String, u64>,
        remove: &[String],
    ) -> Result<()> {
        let (reply, rx) = mpsc::channel();
        self.send_cmd(WorkerCmd::SyncSymbols {
            symbols: symbols.clone(),
            remove: remove.to_vec(),
            reply,
        })?;
        rx.recv()
            .map_err(|_| anyhow!("Persistent live Lua worker stopped"))?
    }

    /// Signal immediate cancellation/shutdown without blocking to join.
    pub fn begin_shutdown(&self) {
        self.shutdown_flag.store(true, SeqCst);
        if let Some(bridge) = &self.ui_bridge {
            bridge.cancel();
        }
        if let Some(tx) = self.cmd_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = tx.send(WorkerCmd::Shutdown);
        }
    }

    /// Unblock any pending UI prompt, cancel in-flight Lua work, and join the
    /// worker thread cleanly so `Backend::Live::drop()` always runs teardown.
    /// A worker stuck in a native call finishes in the background instead of
    /// blocking the caller.
    pub fn shutdown(&self) {
        self.begin_shutdown();
        if let Some(handle) = self.handle.lock().unwrap_or_else(|e| e.into_inner()).take() {
            join_within(handle, SHUTDOWN_GRACE);
        }
    }

    fn send_cmd(&self, cmd: WorkerCmd) -> Result<()> {
        let guard = self.cmd_tx.lock().unwrap_or_else(|e| e.into_inner());
        let tx = guard
            .as_ref()
            .ok_or_else(|| anyhow!("Persistent live Lua VM has been shut down"))?;
        tx.send(cmd)
            .map_err(|_| anyhow!("Persistent live Lua worker stopped"))
    }
}

impl Drop for PersistentLiveLua {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn lua_val_to_string(val: mlua::Value) -> String {
    match val {
        mlua::Value::Nil => String::new(),
        mlua::Value::String(s) => s.to_string_lossy(),
        mlua::Value::Integer(n) => n.to_string(),
        mlua::Value::Number(n) => n.to_string(),
        mlua::Value::Boolean(b) => b.to_string(),
        _ => String::new(),
    }
}

fn merge_external_symbols(
    offline: &RefCell<Offline>,
    names: &RefCell<lookup::Names>,
    symbols: &BTreeMap<String, u64>,
    remove: &[String],
) {
    let mut state = offline.borrow_mut();
    let mut name_map = names.borrow_mut();
    for raw in remove {
        let key = raw.to_ascii_lowercase();
        state.exports.remove(&key);
        if state.symbols.remove(&key).is_some() {
            name_map.register(&key, None);
        }
    }
    for (name, &addr) in symbols {
        let key = name.to_ascii_lowercase();
        if state.symbols.len() < MAX_SYMBOLS || state.symbols.contains_key(&key) {
            state.symbols.insert(key.clone(), addr);
            name_map.register(&key, Some(name.clone()));
        }
    }
}

fn prepare_entry_program(
    lua: &mlua::Lua,
    table: &Table,
    env: &mlua::Table,
    programs_tbl: &mlua::Table,
    index: usize,
) -> Result<()> {
    let entry = table
        .entries
        .get(index)
        .with_context(|| format!("Invalid table entry index {index}"))?;
    let actions = lua.create_table()?;
    let enable_seq = lua.create_table()?;
    let disable_seq = lua.create_table()?;

    if let Some(source) = entry.script.as_deref() {
        let (blocks, mixed) = Script::lua_blocks(source)?;
        let shared_only: Vec<super::Block<'_>> = blocks
            .iter()
            .copied()
            .filter(|b| b.phase == Phase::Shared)
            .collect();
        let enable_only: Vec<super::Block<'_>> = blocks
            .iter()
            .copied()
            .filter(|b| b.phase == Phase::Enable)
            .collect();
        let disable_only: Vec<super::Block<'_>> = blocks
            .iter()
            .copied()
            .filter(|b| b.phase == Phase::Disable)
            .collect();
        if mixed || blocks.is_empty() {
            actions.set("assembly", source)?;
        } else if super::should_merge_shared(lua, &shared_only, &enable_only, &disable_only) {
            let shared_blocks: Vec<(usize, super::Block<'_>)> = blocks
                .iter()
                .copied()
                .enumerate()
                .filter(|(_, b)| b.phase == Phase::Shared)
                .collect();
            let enable_blocks: Vec<(usize, super::Block<'_>)> = blocks
                .iter()
                .copied()
                .enumerate()
                .filter(|(_, b)| b.phase == Phase::Enable)
                .collect();
            let disable_blocks: Vec<(usize, super::Block<'_>)> = blocks
                .iter()
                .copied()
                .enumerate()
                .filter(|(_, b)| b.phase == Phase::Disable)
                .collect();
            let push_separate = |seq: &mlua::Table,
                                 phase: Phase,
                                 later: &[(usize, super::Block<'_>)]|
             -> Result<()> {
                for &(n, block) in later {
                    let f = compile(lua, block).map_err(|e| {
                        anyhow!("{phase:?} block at line {}: {e}", block.first_line)
                    })?;
                    ensure!(f.set_environment(env.clone())?, "Missing Lua environment");
                    let part = lua.create_table()?;
                    part.set("index", n)?;
                    part.set("line", block.first_line)?;
                    part.set(
                        "label",
                        format!("{phase:?} block at line {}", block.first_line),
                    )?;
                    part.set("run", f)?;
                    seq.push(part)?;
                }
                Ok(())
            };
            let push_combined = |seq: &mlua::Table,
                                 phase: Phase,
                                 phase_blocks: &[(usize, super::Block<'_>)],
                                 chunk_count: usize|
             -> Result<()> {
                let mut all_blocks: Vec<super::Block<'_>> =
                    shared_blocks.iter().map(|(_, b)| *b).collect();
                all_blocks.extend(phase_blocks.iter().map(|(_, b)| *b));
                let (first_idx, label_phase, label_line) = phase_blocks
                    .first()
                    .map(|(i, b)| (*i, phase, b.first_line))
                    .unwrap_or_else(|| {
                        (
                            shared_blocks[0].0,
                            Phase::Shared,
                            shared_blocks[0].1.first_line,
                        )
                    });
                let (start_line, combined) = super::join_lua_blocks(&all_blocks);
                let f = super::compile_named(lua, &combined, format!("={label_phase:?}"))
                    .map_err(|e| anyhow!("{label_phase:?} block at line {label_line}: {e}"))?;
                ensure!(f.set_environment(env.clone())?, "Missing Lua environment");
                let part = lua.create_table()?;
                part.set("index", first_idx)?;
                part.set("line", start_line)?;
                part.set("chunks", chunk_count)?;
                part.set(
                    "label",
                    format!("{label_phase:?} block at line {label_line}"),
                )?;
                part.set("run", f)?;
                seq.push(part)?;
                Ok(())
            };
            let lead = super::leading_blocks(&enable_only);
            push_combined(
                &enable_seq,
                Phase::Enable,
                &enable_blocks[..lead],
                shared_blocks.len() + lead,
            )?;
            push_separate(&enable_seq, Phase::Enable, &enable_blocks[lead..])?;
            if !disable_blocks.is_empty() {
                let lead = super::leading_blocks(&disable_only);
                push_combined(&disable_seq, Phase::Disable, &disable_blocks[..lead], lead)?;
                push_separate(&disable_seq, Phase::Disable, &disable_blocks[lead..])?;
            }
        } else {
            let prepare = |b: super::Block<'_>| -> Result<mlua::Function> {
                let f = compile(lua, b)
                    .map_err(|e| anyhow!("{:?} block at line {}: {e}", b.phase, b.first_line))?;
                ensure!(f.set_environment(env.clone())?, "Missing Lua environment");
                Ok(f)
            };
            for phase in [Phase::Shared, Phase::Enable, Phase::Disable] {
                let seq = if phase == Phase::Disable {
                    &disable_seq
                } else {
                    &enable_seq
                };
                let mut parts = Vec::new();
                for (n, &block) in blocks.iter().enumerate().filter(|(_, b)| b.phase == phase) {
                    let part = lua.create_table()?;
                    part.set("index", n)?;
                    part.set("line", block.first_line)?;
                    part.set(
                        "label",
                        format!("{phase:?} block at line {}", block.first_line),
                    )?;
                    part.set("run", prepare(block)?)?;
                    parts.push((block.first_line, part));
                }
                parts.sort_by_key(|(line, _)| *line);
                for (_, part) in parts {
                    seq.push(part)?;
                }
            }
        }
    }

    let opts = entry.options();
    actions.set("direct", true)?;
    actions.set(
        "hideInactive",
        opts.hide_children && !opts.always_hide_children,
    )?;
    actions.set("children", lua.create_table()?)?;
    actions.set("activate", false)?;
    actions.set("deactivate", false)?;
    actions.set("localData", false)?;
    actions.set(true, enable_seq)?;
    actions.set(false, disable_seq)?;
    programs_tbl.raw_set(index, actions)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn worker_main(
    table: Table,
    session: Arc<LiveSession>,
    write_policy: WritePolicy,
    timeout: Duration,
    ui_bridge: Option<Arc<dyn UiBridge>>,
    active_timers: Arc<AtomicUsize>,
    entry_changes: Arc<Mutex<BTreeMap<usize, bool>>>,
    auto_timer_reports: Arc<Mutex<Vec<LivePulseReport>>>,
    auto_pulsing: Arc<AtomicBool>,
    display_values: DisplayValues,
    shutdown_flag: Arc<AtomicBool>,
    profiles: LuaProfiles,
    init_tx: mpsc::Sender<Result<InitOutcome>>,
    cmd_rx: mpsc::Receiver<WorkerCmd>,
) {
    let run_start = Instant::now();
    let deadline = match run_start.checked_add(timeout) {
        Some(d) => d,
        None => {
            let _ = init_tx.send(Err(anyhow!("Lua timeout exceeds supported range")));
            return;
        }
    };
    let progress = Rc::new(
        Progress::with_deadline_and_cancel(deadline, Arc::clone(&shutdown_flag))
            .allow_searches(SEARCH_ALLOWANCE),
    );

    let live_budget = Rc::new(RefCell::new(crate::scan::LiveBudget::default()));
    let backend = Backend::live_with_policy(
        session.as_ref(),
        progress.clone(),
        live_budget.clone(),
        write_policy,
    );
    let memory_width = match backend.width() {
        Ok(w) => Some(w),
        Err(err) => {
            let _ = init_tx.send(Err(err));
            return;
        }
    };
    let lua = match vm() {
        Ok(l) => l,
        Err(err) => {
            let _ = init_tx.send(Err(err.into()));
            return;
        }
    };
    let clock_ud = match lua.create_userdata(clock::Clock::new_live(Arc::clone(&active_timers))) {
        Ok(c) => c,
        Err(err) => {
            let _ = init_tx.send(Err(err.into()));
            return;
        }
    };

    let offline = RefCell::new(Offline::default());
    let names = RefCell::new(lookup::Names::default());
    let writes = Cell::new(WriteReport::default());
    let fatal = Rc::new(RefCell::new(None::<Fatal>));
    let aa_depth = Cell::new(0usize);
    let aa_runs = Cell::new(false);
    let aa_owners = RefCell::new(BTreeMap::new());
    let stack = RefCell::new(Vec::new());
    let output = RefCell::new(Vec::new());
    let output_bytes = Cell::new(0usize);
    let copied = Cell::new(0usize);
    let ui_prompts = Cell::new(0usize);
    let form_events = Cell::new(0usize);
    let lua_env_slot: RefCell<Option<mlua::Table>> = RefCell::new(None);
    let counters = Rc::new(RunCounters::new(profiles));
    let writable = backend.is_writable(false);

    let ctx = HostContext {
        table: &table,
        backend: Some(&backend),
        offline: &offline,
        names: &names,
        writes: &writes,
        fatal: &fatal,
        progress: &progress,
        aa_depth: &aa_depth,
        aa_runs: &aa_runs,
        aa_owners: &aa_owners,
        stack: &stack,
        output: &output,
        output_bytes: &output_bytes,
        copied: &copied,
        lua_env_slot: &lua_env_slot,
        memory_width,
        writable,
        simulate: false,
        extended: true,
        run_start,
        sleep_stats: Some(&counters.sleep),
    };

    let _ = lua.scope(|scope| -> mlua::Result<()> {
        let host = lua.create_table()?;
        host.set("persistentLive", true)?;
        let api = HostApi {
            host: &host,
            scope,
            profile: Some(&counters.native),
        };
        api.bind("recordState", move |_, (index, active): (usize, bool)| {
            entry_changes
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(index, active);
            Ok(())
        })?;
        install_common_host(&api, ctx)?;
        api.bind("dependency", |_, ()| Ok(()))?;
        api.bind("bind", |_, (_i, _p): (usize, usize)| Ok(()))?;
        host.set("hotkeySlots", lua.create_table()?)?;
        let programs_tbl = lua.create_table()?;
        host.set("programs", programs_tbl.clone())?;

        if let Some(forms) = ui_bridge.as_ref().and_then(|bridge| bridge.forms()) {
            let handled = &form_events;
            let source = Arc::clone(&forms);
            api.bind("formEvents", move |lua, ()| {
                let list = forms::events(lua, &source)?;
                handled.set(handled.get() + list.raw_len());
                Ok(list)
            })?;
            api.bind("publishForms", move |_, list: mlua::Table| {
                let mut budget = forms::MAX_SNAPSHOT_BYTES;
                let mut views = Vec::new();
                for view in list.sequence_values::<mlua::Table>() {
                    views.push(forms::control(&view?, 0, &mut budget)?);
                }
                forms.publish(views);
                Ok(())
            })?;
        }
        if let Some(bridge) = ui_bridge.as_ref() {
            let bridge = Arc::clone(bridge);
            let prompt_fatal = fatal.clone();
            let prompt_progress = progress.clone();
            let prompt_count = &ui_prompts;
            api.bind(
                "uiPrompt",
                move |lua,
                      (kind, a1, a2, a3, a4): (
                    String,
                    mlua::Value,
                    mlua::Value,
                    mlua::Value,
                    mlua::Value,
                )| {
                    check_fatal(&prompt_fatal, &prompt_progress)?;
                    let prompt = match kind.as_str() {
                        "input" => UiPrompt::InputQuery {
                            caption: lua_val_to_string(a1),
                            prompt: lua_val_to_string(a2),
                            default_value: lua_val_to_string(a3),
                        },
                        "message" => {
                            let title = lua_val_to_string(a1);
                            let message = lua_val_to_string(a2);
                            let dlg_kind = match a3 {
                                mlua::Value::Integer(n) => u32::try_from(n).unwrap_or(2),
                                mlua::Value::Number(n) => n as u32,
                                _ => 2,
                            };
                            let mut buttons = Vec::new();
                            if let mlua::Value::Table(tbl) = a4 {
                                for b in tbl.sequence_values::<String>() {
                                    buttons.push(b?);
                                }
                            }
                            if buttons.is_empty() {
                                buttons.push("ok".to_owned());
                            }
                            UiPrompt::MessageDialog {
                                title,
                                message,
                                kind: dlg_kind,
                                buttons,
                            }
                        }
                        "selection" => {
                            let title = lua_val_to_string(a1);
                            let caption = lua_val_to_string(a2);
                            let mut items = Vec::new();
                            if let mlua::Value::Table(tbl) = a3 {
                                for item in tbl.sequence_values::<String>() {
                                    items.push(item?);
                                }
                            }
                            UiPrompt::SelectionList {
                                title,
                                caption,
                                items,
                            }
                        }
                        "read_clipboard" => UiPrompt::ReadClipboard,
                        "write_clipboard" => UiPrompt::WriteClipboard(lua_val_to_string(a1)),
                        other => {
                            return Err(Error::runtime(format!("Unknown UI prompt kind: {other}")));
                        }
                    };
                    let interactive = matches!(
                        prompt,
                        UiPrompt::InputQuery { .. }
                            | UiPrompt::MessageDialog { .. }
                            | UiPrompt::SelectionList { .. }
                    ) || (matches!(prompt, UiPrompt::ReadClipboard)
                        && bridge.confirms_clipboard_reads());
                    let answer = if interactive {
                        let next = prompt_count.get() + 1;
                        if next > MAX_LIVE_PROMPTS_PER_CMD {
                            return Err(Error::runtime("Interactive Lua dialog limit exceeded"));
                        }
                        prompt_count.set(next);
                        // Pause cooperative watchdog deadline only while waiting on human input.
                        let (paused_at, saved_deadline) = prompt_progress.pause_deadline();
                        let ans = bridge.prompt(prompt);
                        prompt_progress.resume_deadline(paused_at, saved_deadline);
                        ans
                    } else {
                        // Automatic clipboard calls never extend the cooperative watchdog deadline.
                        bridge.prompt(prompt)
                    };
                    check_fatal(&prompt_fatal, &prompt_progress)?;
                    match answer {
                        Some(UiAnswer::Input(Some(s))) => {
                            Ok(mlua::Value::String(lua.create_string(s)?))
                        }
                        Some(UiAnswer::Message(Some(s))) => {
                            Ok(mlua::Value::String(lua.create_string(s)?))
                        }
                        Some(UiAnswer::Selection(Some(idx))) => {
                            Ok(mlua::Value::Integer(i64::try_from(idx).unwrap_or(-1)))
                        }
                        Some(UiAnswer::Clipboard(s)) => {
                            Ok(mlua::Value::String(lua.create_string(s)?))
                        }
                        Some(UiAnswer::Ack) => Ok(mlua::Value::Boolean(true)),
                        _ => Ok(mlua::Value::Nil),
                    }
                },
            )?;
        }

        let (env, _) = match environment(
            &lua,
            host.clone(),
            records(&lua, &table)?,
            table.version.parse().ok(),
            clock_ud.clone(),
        ) {
            Ok(pair) => pair,
            Err(err) => {
                let _ = init_tx.send(Err(err.into()));
                return Ok(());
            }
        };
        *lua_env_slot.borrow_mut() = Some(env.clone());

        // Lazy compiler for table entries invoked via execute_entry or memrec.Active.
        let prep_env = env.clone();
        let prep_programs = programs_tbl.clone();
        let table_ref = &table;
        api.bind("prepareProgram", move |lua, index: usize| {
            if !prep_programs.contains_key(index)? {
                prepare_entry_program(lua, table_ref, &prep_env, &prep_programs, index)
                    .map_err(Error::external)?;
            }
            Ok(())
        })?;

        // Compile table-level <LuaScript> initializer tabs once.
        let initializers = lua.create_table()?;
        let mut init_count = 0usize;
        for chunk in table.lua_initializers() {
            let func = match compile(&lua, chunk) {
                Ok(f) => f,
                Err(err) => {
                    let _ = init_tx.send(Err(anyhow!(
                        "Table block at line {}: {err}",
                        chunk.first_line
                    )));
                    return Ok(());
                }
            };
            if !func.set_environment(env.clone())? {
                let _ = init_tx.send(Err(anyhow!("Missing Lua environment")));
                return Ok(());
            }
            init_count += 1;
            let tab = lua.create_table()?;
            tab.set("run", func)?;
            tab.set("line", chunk.first_line)?;
            initializers.set(init_count, tab)?;
        }
        if init_count > 0 {
            host.set("init", initializers)?;
        }

        // Install cooperative instruction & wall-time watchdog hook.
        let hook_fatal = fatal.clone();
        let hook_progress = progress.clone();
        let hook_counters = counters.clone();
        lua.set_hook(
            HookTriggers::new().every_nth_instruction(HOOK_INTERVAL),
            move |lua, _| {
                hook_counters
                    .remaining
                    .set(hook_counters.remaining.get().saturating_sub(1));
                if hook_fatal.borrow().is_none() {
                    if hook_progress.cancelled() {
                        *hook_fatal.borrow_mut() = Some(Fatal::stop_reason(&hook_progress));
                    } else if hook_counters.remaining.get() == 0 {
                        *hook_fatal.borrow_mut() = Some(Fatal::InstructionLimit);
                    }
                }
                // Hook failures do not get mlua's normal callback traceback.
                // Capture it here, before pcall unwinds the user's script.
                check_fatal(&hook_fatal, &hook_progress).map_err(|cause| {
                    match lua.traceback(None, 0) {
                        Ok(traceback) => Error::CallbackError {
                            traceback: traceback.to_string_lossy(),
                            cause: Arc::new(cause),
                        },
                        Err(_) => cause,
                    }
                })?;
                Ok(VmState::Continue)
            },
        )?;

        let live_ops: mlua::Table = host.get("liveOps")?;
        let init_fn: mlua::Function = live_ops.get("init")?;
        let exec_fn: mlua::Function = live_ops.get("execute")?;
        let pump_fn: mlua::Function = live_ops.get("pumpTimers")?;
        let clear_failure_fn: mlua::Function = live_ops.get("clearFailure")?;
        let publish_fn: mlua::Function = live_ops.get("publishForms")?;
        let display_fn: mlua::Function = live_ops.get("displayValues")?;
        let publish = || -> Option<String> {
            publish_fn
                .call::<()>(())
                .err()
                .map(|err| format!("[window error] {err}"))
        };

        // Run table-level <LuaScript> initializers once.
        counters.native.reset();
        let timing = RunTiming::enter(run_start, timeout, &counters);
        let init_res = init_fn.call::<usize>(());
        let startup_err = extract_error(
            init_res.map(|_| ()),
            &fatal,
            &progress,
            timing,
            "initialization",
        );
        let mut init_output = drain_output(&output, &output_bytes);
        if let Some(err) = startup_err {
            let _ = init_tx.send(Err(err));
            return Ok(());
        }
        if let Some(err) = publish() {
            init_output.push(err);
        }
        let init_symbols = offline.borrow().symbols.clone();
        if init_tx
            .send(Ok(InitOutcome {
                output: init_output,
                symbols: init_symbols,
            }))
            .is_err()
        {
            return Ok(());
        }

        // Command loop: shares the same VM, globals, symbols, AddressList, and timers.
        let mut timeout = timeout;
        let mut auto_timers: Option<(Duration, WakeCallback)> = None;
        // When to ask for the shown texts again. None while no row has any.
        let mut next_display: Option<Instant> = Some(Instant::now());
        loop {
            if let Some((_, wake)) = &auto_timers
                && next_display.is_some_and(|at| at <= Instant::now())
                && !shutdown_flag.load(SeqCst)
            {
                let texts = reset_command_budgets(
                    &writes,
                    &copied,
                    &ui_prompts,
                    &live_budget,
                    &fatal,
                    &progress,
                    &counters,
                    &shutdown_flag,
                    timeout.min(DISPLAY_TIMEOUT),
                )
                .ok()
                .and_then(|_| {
                    // Display callbacks run on a 500 ms background timer and
                    // must never open blocking modal dialogs.
                    ui_prompts.set(usize::MAX);
                    let result = display_fn.call::<Option<BTreeMap<usize, String>>>(());
                    // Callbacks that hang are asked again after the next command.
                    let failed = result.is_err() || terminal_reason(&fatal, &progress).is_some();
                    recover_after_command(
                        &backend,
                        &clear_failure_fn,
                        &offline,
                        &stack,
                        &fatal,
                        &progress,
                        &counters,
                        &shutdown_flag,
                        failed,
                    );
                    let _ = drain_output(&output, &output_bytes);
                    result.ok().flatten().filter(|_| !failed)
                });
                next_display = texts.is_some().then(|| Instant::now() + DISPLAY_INTERVAL);
                let mut texts = texts.unwrap_or_default();
                for text in texts.values_mut() {
                    if let Some((end, _)) = text.char_indices().nth(MAX_DISPLAY_CHARS) {
                        text.truncate(end);
                    }
                }
                let mut current = display_values.lock().unwrap_or_else(|e| e.into_inner());
                if *current != texts {
                    *current = texts;
                    drop(current);
                    wake();
                }
            }
            if shutdown_flag.load(SeqCst) {
                break;
            }
            let cmd = if let Some((interval, _)) = &auto_timers
                && active_timers.load(Relaxed) > 0
            {
                match cmd_rx.recv_timeout(*interval) {
                    Ok(cmd) => Some(cmd),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else if auto_timers.is_some()
                && let Some(at) = next_display
            {
                match cmd_rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(cmd) => Some(cmd),
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match cmd_rx.recv() {
                    Ok(cmd) => Some(cmd),
                    Err(_) => break,
                }
            };
            if shutdown_flag.load(SeqCst) {
                break;
            }
            let Some(cmd) = cmd.filter(|cmd| !matches!(cmd, WorkerCmd::FormEvents)) else {
                auto_pulsing.store(true, SeqCst);
                form_events.set(0);
                let res = handle_pulse_timers(
                    &backend,
                    &pump_fn,
                    &clear_failure_fn,
                    &clock_ud,
                    &offline,
                    &stack,
                    &writes,
                    &copied,
                    &ui_prompts,
                    &live_budget,
                    &fatal,
                    &progress,
                    &counters,
                    &output,
                    &output_bytes,
                    &shutdown_flag,
                    timeout,
                );
                let pub_err = publish();
                if let Ok(mut report) = res {
                    if let Some(err) = pub_err {
                        report.errors.push(err);
                    }
                    if form_events.get() > 0 {
                        report.fired += form_events.get();
                        report.symbols = Some(offline.borrow().symbols.clone());
                    }
                    if report.fired > 0 {
                        next_display = Some(Instant::now());
                    }
                    let interesting =
                        report.fired > 0 || !report.output.is_empty() || !report.errors.is_empty();
                    if interesting {
                        let mut queue =
                            auto_timer_reports.lock().unwrap_or_else(|e| e.into_inner());
                        if queue.len() >= MAX_AUTO_TIMER_REPORTS {
                            queue.remove(0);
                        }
                        queue.push(report);
                        drop(queue);
                        if let Some((_, wake)) = &auto_timers {
                            wake();
                        }
                    }
                }
                auto_pulsing.store(false, SeqCst);
                continue;
            };
            match cmd {
                WorkerCmd::FormEvents => unreachable!("handled with the timers"),
                WorkerCmd::Shutdown => break,
                WorkerCmd::SetTimeout(next) => timeout = next,
                WorkerCmd::EnableAutoTimers { interval, wake } => {
                    auto_timers = Some((interval, wake));
                }
                WorkerCmd::SyncSymbols {
                    symbols,
                    remove,
                    reply,
                } => {
                    merge_external_symbols(&offline, &names, &symbols, &remove);
                    let _ = reply.send(Ok(()));
                }
                WorkerCmd::ExecuteEntry {
                    index,
                    enable,
                    external_symbols,
                    reply,
                    notify,
                } => {
                    let mut res = handle_execute_entry(
                        &lua,
                        &table,
                        &backend,
                        &env,
                        &programs_tbl,
                        &exec_fn,
                        &clear_failure_fn,
                        &clock_ud,
                        &offline,
                        &names,
                        &stack,
                        &writes,
                        &copied,
                        &ui_prompts,
                        &live_budget,
                        &fatal,
                        &progress,
                        &counters,
                        &output,
                        &output_bytes,
                        &shutdown_flag,
                        timeout,
                        index,
                        enable,
                        &external_symbols,
                    );
                    if let Some(err) = publish()
                        && let Ok(report) = &mut res
                    {
                        report.output.push(err);
                    }
                    next_display = Some(Instant::now());
                    let _ = reply.send(res);
                    if let Some(cb) = notify {
                        cb();
                    }
                }
                WorkerCmd::PulseTimers { reply, notify } => {
                    let mut res = handle_pulse_timers(
                        &backend,
                        &pump_fn,
                        &clear_failure_fn,
                        &clock_ud,
                        &offline,
                        &stack,
                        &writes,
                        &copied,
                        &ui_prompts,
                        &live_budget,
                        &fatal,
                        &progress,
                        &counters,
                        &output,
                        &output_bytes,
                        &shutdown_flag,
                        timeout,
                    );
                    if let Some(err) = publish()
                        && let Ok(report) = &mut res
                    {
                        report.errors.push(err);
                    }
                    if res.as_ref().is_ok_and(|r| r.fired > 0) {
                        next_display = Some(Instant::now());
                    }
                    let _ = reply.send(res);
                    if let Some(cb) = notify {
                        cb();
                    }
                }
            }
        }
        Ok(())
    });

    // Unconditionally resume paused process and detach any active watchpoints.
    backend.teardown_live();
}

fn drain_output(output: &RefCell<Vec<String>>, output_bytes: &Cell<usize>) -> Vec<String> {
    output_bytes.set(0);
    std::mem::take(&mut *output.borrow_mut())
}

#[allow(clippy::too_many_arguments)]
fn reset_command_budgets(
    writes: &Cell<WriteReport>,
    copied: &Cell<usize>,
    ui_prompts: &Cell<usize>,
    live_budget: &RefCell<crate::scan::LiveBudget>,
    fatal: &RefCell<Option<Fatal>>,
    progress: &Progress,
    counters: &RunCounters,
    shutdown_flag: &AtomicBool,
    timeout: Duration,
) -> Result<Instant> {
    ensure!(
        !shutdown_flag.load(SeqCst),
        "Persistent live Lua VM is shutting down"
    );
    let start = Instant::now();
    let deadline = start
        .checked_add(timeout)
        .ok_or_else(|| anyhow!("Lua timeout exceeds supported range"))?;
    progress.reset_deadline(Some(deadline));
    if shutdown_flag.load(SeqCst) {
        anyhow::bail!("Persistent live Lua VM is shutting down");
    }
    counters.reset();
    *fatal.borrow_mut() = None;
    writes.set(WriteReport::default());
    copied.set(0);
    ui_prompts.set(0);
    *live_budget.borrow_mut() = crate::scan::LiveBudget::default();
    Ok(start)
}

#[allow(clippy::too_many_arguments)]
fn recover_after_command(
    backend: &Backend<'_>,
    clear_failure_fn: &mlua::Function,
    offline: &RefCell<Offline>,
    stack: &RefCell<Vec<BTreeMap<String, String>>>,
    fatal: &RefCell<Option<Fatal>>,
    progress: &Progress,
    counters: &RunCounters,
    shutdown_flag: &AtomicBool,
    had_error: bool,
) -> Option<String> {
    if had_error {
        backend.resume_if_paused();
    }
    *fatal.borrow_mut() = None;
    // Unwind any leaked `enter`/`leave` alias frames after a hook abort.
    if let Some(base) = stack.borrow_mut().drain(..).next() {
        offline.borrow_mut().aliases = base;
    }
    // Give `clearFailure` a clean mini-budget so it can reset `busy`/cycles
    // even when the preceding command exhausted its instruction/wall-time cap.
    // After an abort it also runs the [DISABLE] of records already enabled.
    if shutdown_flag.load(SeqCst) {
        return None;
    }
    counters.remaining.set(HOOK_BUDGET);
    progress.reset_deadline(Instant::now().checked_add(RECOVERY_TIMEOUT));
    let problem = clear_failure_fn
        .call::<Option<String>>(())
        .unwrap_or_else(|err| Some(err.to_string()));
    *fatal.borrow_mut() = None;
    problem
}

fn extract_error(
    call_res: mlua::Result<()>,
    fatal: &RefCell<Option<Fatal>>,
    progress: &Progress,
    timing: RunTiming<'_>,
    phase: impl std::fmt::Display,
) -> Option<anyhow::Error> {
    let reason = terminal_reason(fatal, progress);
    let profile = timing.finish(phase, progress, reason.as_ref(), call_res.is_err());
    if let Some(reason) = reason {
        return Some(match reason {
            Fatal::PartialWrite { .. } => reason.into_anyhow(),
            _ => {
                let mut summary = profile.describe(&reason);
                if let Err(err) = call_res {
                    let original = reason.normalize_stop(err).to_string();
                    let context = original
                        .strip_prefix("runtime error: ")
                        .unwrap_or(&original);
                    let detail = match context.split_once('\n') {
                        Some((first, rest)) if first == reason.message() => rest,
                        _ if context == reason.message() => "",
                        _ => &original,
                    };
                    if !detail.is_empty() {
                        summary.push('\n');
                        summary.push_str(detail);
                    }
                }
                profile.append_to(&mut summary);
                anyhow!(summary)
            }
        });
    }
    match call_res {
        Ok(()) => None,
        Err(err) => {
            if lua_error_is_read_only(&err) {
                Some(
                    anyhow::Error::new(crate::scan::AccessError::ReadOnly)
                        .context(format!("{err}")),
                )
            } else {
                Some(err.into())
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_execute_entry(
    lua: &mlua::Lua,
    table: &Table,
    backend: &Backend<'_>,
    env: &mlua::Table,
    programs_tbl: &mlua::Table,
    exec_fn: &mlua::Function,
    clear_failure_fn: &mlua::Function,
    clock_ud: &mlua::AnyUserData,
    offline: &RefCell<Offline>,
    names: &RefCell<lookup::Names>,
    stack: &RefCell<Vec<BTreeMap<String, String>>>,
    writes: &Cell<WriteReport>,
    copied: &Cell<usize>,
    ui_prompts: &Cell<usize>,
    live_budget: &RefCell<crate::scan::LiveBudget>,
    fatal: &RefCell<Option<Fatal>>,
    progress: &Progress,
    counters: &RunCounters,
    output: &RefCell<Vec<String>>,
    output_bytes: &Cell<usize>,
    shutdown_flag: &AtomicBool,
    timeout: Duration,
    index: usize,
    enable: bool,
    external_symbols: &BTreeMap<String, u64>,
) -> Result<LiveStepReport> {
    ensure!(
        index < table.entries.len(),
        "Invalid table entry index {index}"
    );
    merge_external_symbols(offline, names, external_symbols, &[]);
    let start = reset_command_budgets(
        writes,
        copied,
        ui_prompts,
        live_budget,
        fatal,
        progress,
        counters,
        shutdown_flag,
        timeout,
    )?;
    if !programs_tbl.contains_key(index)? {
        prepare_entry_program(lua, table, env, programs_tbl, index)?;
    }

    let timing = RunTiming::enter(start, timeout, counters);
    let call_res = exec_fn.call::<bool>((index, enable)).map(|_| ());
    let action = if enable { "[ENABLE]" } else { "[DISABLE]" };
    let err = extract_error(
        call_res,
        fatal,
        progress,
        timing,
        format_args!("{action} #{}@{index}", table.entries[index].id),
    );
    let problem = recover_after_command(
        backend,
        clear_failure_fn,
        offline,
        stack,
        fatal,
        progress,
        counters,
        shutdown_flag,
        err.is_some(),
    );
    let err = match (err, problem) {
        (Some(err), Some(problem)) => Some(anyhow!("{err:#}\n{problem}")),
        (err, problem) => err.or_else(|| problem.map(|p| anyhow!(p))),
    };

    let out = drain_output(output, output_bytes);
    let symbols = offline.borrow().symbols.clone();
    let active_timers = clock_ud
        .borrow::<clock::Clock>()
        .map(|c| c.active_timer_count())
        .unwrap_or(0);

    Ok(LiveStepReport {
        symbols,
        output: out,
        active_timers,
        error: err.map(|e| format!("{e:#}")),
    })
}

#[allow(clippy::too_many_arguments)]
fn handle_pulse_timers(
    backend: &Backend<'_>,
    pump_fn: &mlua::Function,
    clear_failure_fn: &mlua::Function,
    clock_ud: &mlua::AnyUserData,
    offline: &RefCell<Offline>,
    stack: &RefCell<Vec<BTreeMap<String, String>>>,
    writes: &Cell<WriteReport>,
    copied: &Cell<usize>,
    ui_prompts: &Cell<usize>,
    live_budget: &RefCell<crate::scan::LiveBudget>,
    fatal: &RefCell<Option<Fatal>>,
    progress: &Progress,
    counters: &RunCounters,
    output: &RefCell<Vec<String>>,
    output_bytes: &Cell<usize>,
    shutdown_flag: &AtomicBool,
    timeout: Duration,
) -> Result<LivePulseReport> {
    let start = reset_command_budgets(
        writes,
        copied,
        ui_prompts,
        live_budget,
        fatal,
        progress,
        counters,
        shutdown_flag,
        timeout,
    )?;
    let before_callbacks = clock_ud.borrow_mut::<clock::Clock>()?.begin_live_pulse();
    let mut errors = Vec::new();
    let timing = RunTiming::enter(start, timeout, counters);
    match pump_fn.call::<mlua::Table>(()) {
        Ok(tbl) => {
            for msg in tbl.sequence_values::<String>().flatten() {
                errors.push(msg);
            }
        }
        Err(err) => {
            let err = match terminal_reason(fatal, progress) {
                Some(reason) => reason.normalize_stop(err),
                None => err,
            };
            errors.push(err.to_string());
        }
    }
    let reason = terminal_reason(fatal, progress);
    let fired = clock_ud
        .borrow::<clock::Clock>()?
        .report
        .callbacks
        .saturating_sub(before_callbacks);
    let profile = (fired > 0 || !errors.is_empty() || reason.is_some())
        .then(|| timing.finish("timers", progress, reason.as_ref(), !errors.is_empty()));
    match reason {
        Some(reason @ Fatal::PartialWrite { .. }) => {
            let message = format!("{:#}", reason.into_anyhow());
            if !errors.iter().any(|e| e.contains(&message)) {
                errors.push(message);
            }
        }
        Some(reason) => {
            let profile = profile.expect("terminal timer pulse was profiled");
            let message = profile.describe(&reason);
            // Lua may have caught and annotated the same watchdog error. Keep
            // its timer context without reporting the interruption twice.
            if let Some(error) = errors
                .iter_mut()
                .rev()
                .find(|e| e.contains(reason.message()))
            {
                *error = error.replacen(reason.message(), &message, 1);
                profile.append_to(error);
            } else {
                let mut message = message;
                profile.append_to(&mut message);
                errors.push(message);
            }
        }
        None => {}
    }
    let problem = recover_after_command(
        backend,
        clear_failure_fn,
        offline,
        stack,
        fatal,
        progress,
        counters,
        shutdown_flag,
        !errors.is_empty(),
    );
    errors.extend(problem);

    let out = drain_output(output, output_bytes);
    let active_timers = clock_ud.borrow::<clock::Clock>()?.active_timer_count();
    let symbols = (fired > 0).then(|| offline.borrow().symbols.clone());
    Ok(LivePulseReport {
        fired,
        output: out,
        errors,
        active_timers,
        symbols,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_cancellation_keeps_the_trace_and_only_the_actual_stop_reason() {
        let counters = RunCounters::new(LuaProfiles::default());
        let progress = Progress::default();
        for reason in [Fatal::WallTime, Fatal::Cancelled] {
            for source in [
                Error::external(crate::scan::AccessError::Cancelled),
                Error::external(anyhow::Error::new(crate::scan::AccessError::Cancelled)),
            ] {
                let err = Error::CallbackError {
                    traceback: "stack traceback:\n\tEnable:9: in main chunk".into(),
                    cause: Arc::new(source),
                };
                let message = extract_error(
                    Err(err),
                    &RefCell::new(Some(reason.clone())),
                    &progress,
                    RunTiming::enter(Instant::now(), Duration::from_secs(5), &counters),
                    "[ENABLE] #42@0",
                )
                .unwrap()
                .to_string();
                assert!(message.starts_with(reason.message()), "{message}");
                assert!(message.contains("Enable:9:"), "{message}");
                assert!(!message.contains("Scan cancelled"), "{message}");
                assert_eq!(message.matches(reason.message()).count(), 1);
            }
            let script = Error::runtime("Scan cancelled");
            assert!(
                reason
                    .normalize_stop(script)
                    .to_string()
                    .contains("Scan cancelled")
            );
        }
    }

    #[test]
    fn extract_error_preserves_distinct_lua_context_and_handles_missing_context() {
        let counters = RunCounters::new(LuaProfiles::default());
        let progress = Progress::default();
        let fatal = RefCell::new(Some(Fatal::Cancelled));
        let describe = |result| {
            extract_error(
                result,
                &fatal,
                &progress,
                RunTiming::enter(Instant::now(), Duration::from_secs(5), &counters),
                "initialization",
            )
            .unwrap()
            .to_string()
        };
        let detail = "example.lua:42: interrupted\nstack traceback:\n\tother.lua:3";
        let message = describe(Err(Error::runtime(detail)));
        assert!(message.starts_with("Lua execution cancelled · initialization"));
        assert!(message.ends_with(detail));
        let bare = describe(Ok(()));
        assert!(!bare.contains('\n'));
        let repeated = describe(Err(Error::runtime("Lua execution cancelled")));
        assert_eq!(repeated.matches("Lua execution cancelled").count(), 1);
    }
}
