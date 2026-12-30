//! Breakpoints and steps for an agent. The game must never stay paused because
//! an agent has forgotten it, so it goes on after a while without calls.
use super::{Server, WatchRegisters, hex, registers};
use anyhow::{Context, Result, bail, ensure};
use cheat_star::scan::{
    DebugCommand, DebugRegister, DebugSnapshot, GameDebugger, GpReg, MAX_BREAKPOINTS, Session,
    StopReason,
};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

const PATIENCE: Duration = Duration::from_secs(120);
/// How long a step may take before the agent gets an answer.
const STEP: Duration = Duration::from_secs(10);
const MAX_WAIT: u64 = 30;
const MAX_STEPS: usize = 100;

struct Held {
    /// `None` after the game was let go.
    debugger: Option<GameDebugger>,
    /// End of the last call, or start of the pause.
    since: Instant,
    paused: bool,
}

/// Lets the game go when dropped.
pub(super) struct Debugging(Arc<Mutex<Held>>);

impl Drop for Debugging {
    fn drop(&mut self) {
        self.held().debugger = None;
    }
}

fn lock(held: &Mutex<Held>) -> MutexGuard<'_, Held> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Debugging {
    /// `tell` hears whether the game is paused.
    fn start(
        session: Arc<Session>,
        patience: Duration,
        tell: impl Fn(bool) + Send + 'static,
    ) -> Result<Self> {
        let held = Arc::new(Mutex::new(Held {
            debugger: None,
            since: Instant::now(),
            paused: false,
        }));
        let watched = Arc::downgrade(&held);
        // Before the game is touched, since this may fail.
        thread::Builder::new()
            .name("agent debugger".into())
            .spawn(move || {
                let mut told = false;
                while let Some(held) = watched.upgrade() {
                    let mut now = lock(&held);
                    let paused = now.debugger.as_ref();
                    let paused = paused.is_some_and(|d| d.snapshot().paused.is_some());
                    if paused && !now.paused {
                        now.since = Instant::now();
                    }
                    now.paused = paused;
                    if paused && now.since.elapsed() > patience {
                        now.debugger = None;
                        now.paused = false;
                    }
                    if now.paused != told {
                        told = now.paused;
                        tell(told);
                    }
                    drop(now);
                    drop(held);
                    thread::sleep(Duration::from_millis(50));
                }
                if told {
                    tell(false);
                }
            })?;
        let debugging = Self(held);
        let debugger = GameDebugger::start(session)?;
        debugging.held().debugger = Some(debugger);
        Ok(debugging)
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        lock(&self.0)
    }

    /// The agent is still at work.
    pub(super) fn touch(&self) {
        self.held().since = Instant::now();
    }

    fn with<T>(&self, work: impl FnOnce(&GameDebugger) -> Result<T>) -> Result<T> {
        let held = self.held();
        let debugger = held.debugger.as_ref();
        work(debugger.context(
            "The game went on without the debugger, because it was paused for 2 minutes without a call. Use set_breakpoints to begin again",
        )?)
    }

    fn snapshot(&self) -> Result<DebugSnapshot> {
        self.with(|debugger| {
            let now = debugger.snapshot();
            ensure!(
                now.active,
                "The debugger has left the game: {}",
                now.error.as_deref().unwrap_or("the game was closed")
            );
            Ok(now)
        })
    }
}

fn settled(now: &DebugSnapshot) -> bool {
    now.paused.is_some() && !now.stepping
}

fn bits(cs: u64) -> usize {
    if cs == 0x23 { 32 } else { 64 }
}

fn register(name: &str, bits: usize) -> Result<DebugRegister> {
    const NAMES: [(&str, GpReg); 8] = [
        ("ax", GpReg::Rax),
        ("bx", GpReg::Rbx),
        ("cx", GpReg::Rcx),
        ("dx", GpReg::Rdx),
        ("si", GpReg::Rsi),
        ("di", GpReg::Rdi),
        ("bp", GpReg::Rbp),
        ("sp", GpReg::Rsp),
    ];
    const MORE: [(&str, GpReg); 8] = [
        ("r8", GpReg::R8),
        ("r9", GpReg::R9),
        ("r10", GpReg::R10),
        ("r11", GpReg::R11),
        ("r12", GpReg::R12),
        ("r13", GpReg::R13),
        ("r14", GpReg::R14),
        ("r15", GpReg::R15),
    ];
    let name = name.trim().to_lowercase();
    let first = if bits == 32 { 'e' } else { 'r' };
    if name == "flags" {
        return Ok(DebugRegister::Flags);
    }
    if let Some(rest) = name.strip_prefix(first) {
        if rest == "ip" {
            return Ok(DebugRegister::InstructionPointer);
        }
        if let Some((_, found)) = NAMES.iter().find(|(known, _)| *known == rest) {
            return Ok(DebugRegister::General(*found));
        }
    }
    let more = MORE.iter().find(|(known, _)| bits == 64 && *known == name);
    more.map(|(_, found)| DebugRegister::General(*found))
        .with_context(|| {
            format!("Unknown register {name}. In this code use names such as {first}ax, {first}ip or flags")
        })
}

impl Server {
    fn debugging(&self) -> Result<&Debugging> {
        self.debugging
            .as_ref()
            .context("The debugger is not in use. Call set_breakpoints first")
    }

    /// Wait until the game is as wanted. `None` if that takes too long.
    fn debugger_until(
        &self,
        limit: Duration,
        wanted: impl Fn(&DebugSnapshot) -> bool,
    ) -> Result<Option<DebugSnapshot>> {
        let debugging = self.debugging()?;
        let started = Instant::now();
        loop {
            let now = debugging.snapshot()?;
            if wanted(&now) {
                return Ok(Some(now));
            }
            if started.elapsed() >= limit {
                return Ok(None);
            }
            ensure!(!self.progress.cancelled(), "Cancelled");
            if let Some(host) = &self.host {
                host.allows_debugger()?;
            }
            thread::sleep(Duration::from_millis(1));
        }
    }

    pub(super) fn set_breakpoints(&mut self, addresses: &[String]) -> Result<Value> {
        ensure!(
            self.state.watcher.is_none() && self.state.insn_watcher.is_none(),
            "A watch is active. Call watch_results first"
        );
        ensure!(
            addresses.len() <= MAX_BREAKPOINTS,
            "At most {MAX_BREAKPOINTS} breakpoints are possible"
        );
        let game = self.game()?.clone();
        let mut wanted = Vec::new();
        for text in addresses {
            let at = self.address(text)?;
            let code = game.disassemble(at, 1)?;
            ensure!(
                code.first().is_some_and(|insn| insn.valid),
                "There is no instruction at {text}"
            );
            wanted.push(at);
        }
        wanted.sort_unstable();
        wanted.dedup();
        // One that has let the game go cannot be used again.
        if self
            .debugging
            .as_ref()
            .is_none_or(|d| d.snapshot().is_err())
        {
            self.debugging = None;
            let host = self.host.clone();
            let tell = move |paused| {
                if let Some(host) = &host {
                    host.show_paused(paused);
                }
            };
            self.debugging = Some(Debugging::start(game, PATIENCE, tell)?);
        }
        let command = DebugCommand::Breakpoints(wanted.clone());
        self.debugging()?.with(|debugger| debugger.send(command))?;
        let set = |now: &DebugSnapshot| {
            now.breakpoints
                .iter()
                .map(|(at, _)| *at)
                .eq(wanted.iter().copied())
        };
        self.debugger_until(STEP, set)?
            .context("The game does not react to the debugger")?;
        self.debugger_state(0)
    }

    pub(super) fn debugger_state(&self, wait_seconds: u64) -> Result<Value> {
        ensure!(
            wait_seconds <= MAX_WAIT,
            "wait_seconds must be 0 to {MAX_WAIT}"
        );
        self.debugger_until(Duration::from_secs(wait_seconds), settled)?;
        self.debugging()?.with(|debugger| {
            let now = debugger.snapshot();
            let place = |at| debugger.place(at).unwrap_or_else(|| format!("{at:X}"));
            let breakpoints: Vec<Value> = now
                .breakpoints
                .iter()
                .map(|(at, hits)| json!({"address":place(*at),"hits":hits}))
                .collect();
            let mut answer = json!({"state":"running","breakpoints":breakpoints});
            let (Some(reason), Some(regs), false) = (now.paused, now.registers, now.stepping)
            else {
                answer["next"] = json!(if now.stepping {
                    "The step has not finished: the game may wait for something. Call debugger_state again, or debugger_run with pause"
                } else {
                    "Ask the user to do in the game what runs the instruction, then call debugger_state"
                });
                return Ok(answer);
            };
            let bits = bits(regs.cs);
            let view = debugger.view(regs.rip, regs.rsp, bits as u32)();
            let code: Vec<String> = view
                .code
                .iter()
                .take(12)
                .map(|insn| {
                    let mut line = format!("{} | {}", place(insn.address), insn.text);
                    if let Some(to) = insn.branch_target.and_then(|at| debugger.place(at)) {
                        line += &format!(" -> {to}");
                    }
                    line
                })
                .collect();
            let stack: Vec<Value> = view
                .stack
                .iter()
                .take(16)
                .map(|slot| {
                    let mut row = json!({"address":format!("{:X}", slot.address),"value":format!("{:X}", slot.value)});
                    if let Some(place) = &slot.place {
                        row["place"] = json!(place);
                    }
                    if slot.returns {
                        row["return_address"] = json!(true);
                    }
                    row
                })
                .collect();
            answer["state"] = json!("paused");
            answer["reason"] = json!(match reason {
                StopReason::Pause => "pause",
                StopReason::Breakpoint => "breakpoint",
                StopReason::Step => "step",
            });
            answer["thread"] = json!(now.tid);
            answer["at"] = json!(place(regs.rip));
            answer["code"] = json!(code);
            answer["registers"] = registers(&WatchRegisters::from(regs), bits);
            answer["flags"] = json!(format!("{:X}", regs.eflags));
            answer["stack"] = json!(stack);
            Ok(answer)
        })
    }

    pub(super) fn debugger_run(
        &self,
        action: &str,
        address: Option<&str>,
        count: Option<usize>,
    ) -> Result<Value> {
        let count = count.unwrap_or(1);
        ensure!(
            (1..=MAX_STEPS).contains(&count),
            "count must be 1 to {MAX_STEPS}"
        );
        ensure!(
            count == 1 || matches!(action, "into" | "over"),
            "count only works with into and over"
        );
        ensure!(
            address.is_none() || action == "to",
            "address only works with to"
        );
        let before = self.debugging()?.snapshot()?;
        if action == "pause" {
            self.debugging()?.with(|d| d.send(DebugCommand::Pause))?;
            self.debugger_until(STEP, settled)?;
            return self.debugger_state(0);
        }
        ensure!(
            settled(&before),
            "The game is not paused. Call debugger_state until it is, or debugger_run with pause"
        );
        let command = match action {
            "continue" => {
                self.debugging()?.with(|d| d.send(DebugCommand::Continue))?;
                let moved =
                    |now: &DebugSnapshot| now.paused.is_none() || now.revision > before.revision;
                self.debugger_until(STEP, moved)?;
                return self.debugger_state(0);
            }
            "into" => DebugCommand::StepInto,
            "over" => DebugCommand::StepOver,
            "out" => DebugCommand::StepOut,
            "to" => {
                let at = address.context("to needs an address")?;
                DebugCommand::RunTo(self.address(at)?)
            }
            _ => bail!("action must be pause, continue, into, over, out or to"),
        };
        let mut steps = Vec::new();
        let mut last = before;
        for _ in 0..count {
            let Some(old) = last.registers else { break };
            let bits = bits(old.cs);
            let mut step = self.debugging()?.with(|debugger| {
                let view = debugger.view(old.rip, old.rsp, bits as u32)();
                let text = view.code.first().map(|insn| insn.text.clone());
                let at = debugger.place(old.rip);
                debugger.send(command.clone())?;
                Ok(json!({"at":at.unwrap_or_else(|| format!("{:X}", old.rip)),"instruction":text}))
            })?;
            let next = |now: &DebugSnapshot| settled(now) && now.revision > last.revision;
            let Some(now) = self.debugger_until(STEP, next)? else {
                let now = self.debugging()?.snapshot()?;
                if let (Some(refused), true) = (now.refused, now.paused.is_some()) {
                    bail!("{refused}");
                }
                steps.push(step);
                break;
            };
            if let Some(new) = now.registers {
                let old = registers(&WatchRegisters::from(old), bits);
                let mut changed = registers(&WatchRegisters::from(new), bits);
                if let Some(changed) = changed.as_object_mut() {
                    changed.retain(|name, value| old[name.as_str()] != *value);
                }
                step["changed"] = changed;
            }
            steps.push(step);
            let ended = now.paused != Some(StopReason::Step);
            last = now;
            if ended {
                break;
            }
        }
        let mut answer = self.debugger_state(0)?;
        if matches!(action, "into" | "over") {
            answer["steps"] = json!(steps);
        }
        Ok(answer)
    }

    pub(super) fn set_register(&self, name: &str, value: &str) -> Result<Value> {
        let before = self.debugging()?.snapshot()?;
        let regs = before.registers.filter(|_| settled(&before));
        let bits = bits(regs.context("The game is not paused")?.cs);
        let value = hex(value)?;
        ensure!(
            bits == 64 || value <= u64::from(u32::MAX),
            "This code has 32-bit registers"
        );
        let command = DebugCommand::SetRegister(register(name, bits)?, value);
        self.debugging()?.with(|debugger| debugger.send(command))?;
        let now = self
            .debugger_until(STEP, |now| now.revision > before.revision)?
            .context("The game does not react to the debugger")?;
        if let Some(refused) = now.refused {
            bail!("{refused}");
        }
        self.debugger_state(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cheat_star::scan::Launched;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    #[test]
    fn a_forgotten_game_goes_on() {
        let game = Launched::spawn(std::process::Command::new("sleep").arg("60")).unwrap();
        let session = Arc::new(game.attach().unwrap());
        let told = Arc::<AtomicUsize>::default();
        let count = told.clone();
        let tell = move |paused| {
            count.fetch_add(if paused { 1 } else { 100 }, SeqCst);
        };
        let start = || Debugging::start(session.clone(), Duration::from_millis(600), tell.clone());
        let debugging = start().unwrap();
        let wait = |wanted: &dyn Fn() -> bool| {
            let started = Instant::now();
            while !wanted() {
                assert!(started.elapsed() < Duration::from_secs(10));
                thread::sleep(Duration::from_millis(5));
            }
        };
        debugging.with(|d| d.send(DebugCommand::Pause)).unwrap();
        wait(&|| told.load(SeqCst) == 1);
        // Calls keep it paused.
        for _ in 0..10 {
            debugging.touch();
            thread::sleep(Duration::from_millis(100));
        }
        assert!(debugging.snapshot().unwrap().paused.is_some());
        wait(&|| told.load(SeqCst) == 101);
        assert!(debugging.snapshot().is_err());
        // Nothing holds the game any more.
        let again = start().unwrap();
        assert!(again.snapshot().unwrap().paused.is_none());
        drop(again);
        drop(debugging);
        drop(start().unwrap());
    }

    #[test]
    fn registers_fit_the_code() {
        assert_eq!(
            register("RAX", 64).unwrap(),
            DebugRegister::General(GpReg::Rax)
        );
        assert_eq!(
            register("eip", 32).unwrap(),
            DebugRegister::InstructionPointer
        );
        for (name, bits) in [("eax", 64), ("rax", 32), ("r8", 32), ("xmm0", 64), ("", 64)] {
            assert!(register(name, bits).is_err(), "{name}");
        }
    }
}
