//! Breakpoints and single steps for a live process.
//!
//! Breakpoints use the debug registers, so the code of the target is never
//! changed. All threads stop together. A step moves one thread, and the others
//! only if that thread turns out to wait for them.

use crate::debug::{GpReg, Registers};
use crate::error::PtraceError;
use crate::lock::PidGuard;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread::JoinHandle;

/// One debug register is kept for steps over calls and out of functions.
pub const MAX_BREAKPOINTS: usize = 3;

/// A register that can be changed while the target is paused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugRegister {
    /// Only the full 64-bit registers.
    General(GpReg),
    InstructionPointer,
    Flags,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DebugCommand {
    /// Replaces all breakpoints, at most [`MAX_BREAKPOINTS`].
    Breakpoints(Vec<u64>),
    Pause,
    Continue,
    /// One instruction, also into a called function.
    StepInto,
    /// One instruction, but a called function runs to its end.
    StepOver,
    /// Until the current function has returned.
    StepOut,
    /// Until any thread arrives at this address or at a breakpoint.
    RunTo(u64),
    SelectThread(u32),
    SetRegister(DebugRegister, u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    Pause,
    Breakpoint,
    Step,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DebugThread {
    pub tid: u32,
    pub rip: u64,
}

#[derive(Clone, Debug, Default)]
pub struct DebugSnapshot {
    /// Why the target is paused. `None` while it runs.
    pub paused: Option<StopReason>,
    /// A step has not finished yet.
    pub stepping: bool,
    /// The thread that steps move.
    pub tid: Option<u32>,
    pub registers: Option<Registers>,
    /// Empty while the target runs.
    pub threads: Vec<DebugThread>,
    /// Addresses with the number of stops there.
    pub breakpoints: Vec<(u64, u64)>,
    /// Counts pauses and changes made while paused.
    pub revision: u64,
    /// False once the debugger has left the target.
    pub active: bool,
    /// Why it has left.
    pub error: Option<String>,
    /// Why the last command was refused.
    pub refused: Option<String>,
}

/// Leaves the target running and without breakpoints when dropped.
pub struct Debugger {
    commands: mpsc::Sender<DebugCommand>,
    shared: Arc<Mutex<DebugSnapshot>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<(), PtraceError>>>,
    guard: Option<PidGuard>,
}

impl Debugger {
    /// Attaches to every thread of `pid`, which goes on running.
    pub fn start(pid: u32) -> Result<Self, PtraceError> {
        if pid == std::process::id() {
            return Err(PtraceError::InvalidArgument(
                "cannot debug this process itself".into(),
            ));
        }
        let guard = PidGuard::acquire(pid, "Debugger")?;
        let (commands, received) = mpsc::channel();
        let (ready, started) = mpsc::sync_channel(1);
        let shared = Arc::<Mutex<DebugSnapshot>>::default();
        let stop = Arc::<AtomicBool>::default();
        let (state, stopping) = (shared.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name(format!("cs-debugger-{pid}"))
            .spawn(move || imp::run(pid, &received, state, &stopping, &ready))
            .map_err(PtraceError::Io)?;
        match started.recv() {
            Ok(Ok(())) => Ok(Self {
                commands,
                shared,
                stop,
                thread: Some(thread),
                guard: Some(guard),
            }),
            failed => {
                let _ = thread.join();
                Err(match failed {
                    Ok(Err(err)) => err,
                    _ => PtraceError::Io(std::io::Error::other("debugger thread ended")),
                })
            }
        }
    }

    /// Commands run in order. [`Self::snapshot`] shows their effect.
    pub fn send(&self, command: DebugCommand) {
        // Fails only after the debugger has left, which the snapshot tells.
        let _ = self.commands.send(command);
    }

    pub fn snapshot(&self) -> DebugSnapshot {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Removes the breakpoints, lets the target run and detaches.
    pub fn stop(&mut self) -> Result<(), PtraceError> {
        self.stop.store(true, Ordering::Release);
        let result = match self.thread.take() {
            Some(thread) => thread.join().unwrap_or_else(|_| {
                Err(PtraceError::Io(std::io::Error::other(
                    "debugger thread panicked",
                )))
            }),
            None => Ok(()),
        };
        // Only now may something else attach.
        self.guard = None;
        result
    }
}

impl Drop for Debugger {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// What an instruction does to the flow of the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flow {
    Call,
    Return,
    PushFlags,
    /// `int3` or `int 3` of the program itself.
    Trap,
    /// A string instruction that stops after every repetition.
    Repeat,
    Other,
}

fn flow(code: &[u8], wide: bool) -> Flow {
    let mut repeat = false;
    let mut rest = code;
    while let [prefix, after @ ..] = rest {
        match prefix {
            0xF2 | 0xF3 => repeat = true,
            0x26 | 0x2E | 0x36 | 0x3E | 0x64..=0x67 | 0xF0 => {}
            0x40..=0x4F if wide => {}
            _ => break,
        }
        rest = after;
    }
    match rest {
        [0xE8, ..] => Flow::Call,
        // The middle bits of the second byte choose the operation.
        [0xFF, form, ..] if matches!((form >> 3) & 7, 2 | 3) => Flow::Call,
        [0x9A, ..] if !wide => Flow::Call,
        [0xC2 | 0xC3 | 0xCA | 0xCB, ..] => Flow::Return,
        [0x9C, ..] => Flow::PushFlags,
        [0xCC, ..] | [0xCD, 3, ..] => Flow::Trap,
        [0x6C..=0x6F | 0xA4..=0xA7 | 0xAA..=0xAF, ..] if repeat => Flow::Repeat,
        _ => Flow::Other,
    }
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
mod imp {
    use super::*;

    pub(super) fn run(
        _: u32,
        _: &mpsc::Receiver<DebugCommand>,
        _: Arc<Mutex<DebugSnapshot>>,
        _: &AtomicBool,
        ready: &mpsc::SyncSender<Result<(), PtraceError>>,
    ) -> Result<(), PtraceError> {
        let _ = ready.send(Err(PtraceError::Unsupported(
            "the debugger needs x86_64 Linux".into(),
        )));
        Ok(())
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod imp {
    use super::*;
    use crate::debug::imp::{
        EFLAGS_RF, STOP_TIMEOUT, TrackedTid, detach_all_cleanly, initial_attach_and_arm,
        registers_from_libc,
    };
    use crate::debug::{WatchKind, WatchSize, encode_dr7};
    use crate::sys::{
        WaitOutcome, await_stop, is_group_stop_signal, ptrace_cont, ptrace_get_debugreg,
        ptrace_geteventmsg, ptrace_getregs, ptrace_interrupt, ptrace_listen, ptrace_peekdata,
        ptrace_pokedata, ptrace_set_debugreg, ptrace_setregs, ptrace_singlestep, step_trap_queued,
        stopped_by_hardware_trap, waitpid_tid_nohang,
    };
    use std::collections::BTreeMap;
    use std::fs::File;
    use std::os::unix::fs::FileExt;
    use std::time::{Duration, Instant};

    const SLOTS: usize = 4;
    const CS_32: u64 = 0x23;
    const TRAP_FLAG: u64 = 1 << 8;
    const MAX_INSTRUCTION: u64 = 15;
    const MIN_SLEEP: Duration = Duration::from_micros(250);
    const MAX_SLEEP: Duration = Duration::from_millis(4);
    /// A step ends within microseconds, so do not sleep right away.
    const SPIN: Duration = Duration::from_micros(200);
    /// A thread that steps for longer may wait for another one.
    const ALONE: Duration = Duration::from_millis(200);

    const PUBLISH: Duration = Duration::from_millis(50);

    type Done<T = ()> = Result<T, PtraceError>;

    #[derive(Clone, Copy, Default)]
    struct Thread {
        stopped: bool,
        /// To be delivered when it runs again.
        signal: libc::c_int,
        /// Stopped by job control.
        group: bool,
        /// Version of the breakpoints in its debug registers.
        plan: u64,
        /// Address of a breakpoint for this thread alone.
        own: Option<u64>,
        /// A breakpoint here was reported and must not stop it again.
        reported: Option<u64>,
        stepping: bool,
        step_done: bool,
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Goal {
        Into,
        Over,
        Out,
    }

    #[derive(Clone, Copy)]
    enum Phase {
        /// One instruction runs. Holds where it began.
        Step { rip: u64, rsp: u64, flow: Flow },
        /// The thread runs to `at`. A deeper stack is a recursion.
        Until { at: u64, least: u64, again: bool },
    }

    #[derive(Clone, Copy)]
    struct Job {
        tid: u32,
        goal: Goal,
        /// Stack pointer at the beginning.
        depth: u64,
        phase: Phase,
        since: Instant,
    }

    enum Seen {
        Nothing,
        /// Arrived at a breakpoint, before the instruction there.
        Break(u64),
        StepDone,
    }

    struct World {
        memory: File,
        threads: BTreeMap<u32, Thread>,
        /// All threads are to stay stopped, except one that steps.
        held: bool,
        plan: u64,
        breakpoints: Vec<(u64, u64)>,
        cursor: Option<u64>,
        job: Option<Job>,
        selected: Option<u32>,
        paused: Option<StopReason>,
        revision: u64,
        refused: Option<String>,
    }

    /// The end of one thread is not an error.
    fn unless_gone<T>(result: Done<T>) -> Done<Option<T>> {
        match result {
            Ok(value) => Ok(Some(value)),
            Err(PtraceError::ProcessExited) => Ok(None),
            Err(err) => Err(err),
        }
    }

    impl World {
        fn arrive(&mut self, tid: u32, status: libc::c_int) -> Done<Seen> {
            let seen = self.absorb(tid, status);
            Ok(unless_gone(seen)?.unwrap_or(Seen::Nothing))
        }

        /// Take note of a stop. The thread stays stopped.
        fn absorb(&mut self, tid: u32, status: libc::c_int) -> Done<Seen> {
            let event = (status >> 16) & 0xffff;
            let signal = libc::WSTOPSIG(status);
            let Some(thread) = self.threads.get_mut(&tid) else {
                return Ok(Seen::Nothing);
            };
            thread.stopped = true;
            thread.signal = 0;
            thread.group = false;
            match event {
                0 if signal == libc::SIGTRAP => {}
                0 => {
                    thread.signal = signal;
                    return Ok(Seen::Nothing);
                }
                libc::PTRACE_EVENT_EXEC => return Err(PtraceError::ProcessReplaced),
                libc::PTRACE_EVENT_CLONE => {
                    if let Ok(child) = u32::try_from(ptrace_geteventmsg(tid)?) {
                        self.threads.entry(child).or_default();
                    }
                    return Ok(Seen::Nothing);
                }
                _ => {
                    if is_group_stop_signal(signal) {
                        (thread.signal, thread.group) = (signal, true);
                    }
                    // The kernel reports this before the end of the step.
                    if std::mem::take(&mut thread.stepping) && step_trap_queued(tid)? {
                        thread.stepping = true;
                        thread.stopped = false;
                        ptrace_cont(tid, 0)?;
                        let status = await_stop(tid, STOP_TIMEOUT)?;
                        return self.absorb(tid, status);
                    }
                    return Ok(Seen::Nothing);
                }
            }
            let hardware =
                stopped_by_hardware_trap(tid)? || ptrace_get_debugreg(tid, 6)? & 0b1111 != 0;
            ptrace_set_debugreg(tid, 6, 0)?;
            let rip = ptrace_getregs(tid)?.rip;
            if std::mem::take(&mut thread.stepping) {
                match self.job.map(|job| job.phase) {
                    Some(Phase::Step { rip: from, .. }) if hardware && rip == from => {}
                    Some(Phase::Step {
                        flow: Flow::Trap, ..
                    }) => {
                        thread.signal = libc::SIGTRAP;
                        return Ok(Seen::Nothing);
                    }
                    _ => {
                        thread.step_done = true;
                        return Ok(Seen::StepDone);
                    }
                }
            }
            if hardware {
                return Ok(Seen::Break(rip));
            }
            // A trap of the program itself.
            thread.signal = signal;
            Ok(Seen::Nothing)
        }

        /// Stop every thread. Breakpoints reached meanwhile are not lost: they
        /// stop the thread again as soon as it runs.
        fn hold(&mut self) -> Done {
            self.held = true;
            let running = |world: &Self| -> Vec<u32> {
                let threads = world.threads.iter();
                threads
                    .filter(|(_, t)| !t.stopped)
                    .map(|(tid, _)| *tid)
                    .collect()
            };
            for tid in running(self) {
                // New threads stop by themselves.
                unless_gone(ptrace_interrupt(tid))?;
            }
            let started = Instant::now();
            loop {
                let waiting = running(self);
                // A thread that hangs in the kernel stops later.
                if waiting.is_empty() || started.elapsed() > STOP_TIMEOUT {
                    return Ok(());
                }
                for tid in waiting {
                    match waitpid_tid_nohang(tid) {
                        Ok(WaitOutcome::StillRunning) => {}
                        Ok(WaitOutcome::Stopped(status)) => {
                            self.arrive(tid, status)?;
                        }
                        Ok(WaitOutcome::Exited) | Err(PtraceError::ProcessExited) => {
                            self.forget(tid);
                        }
                        Err(err) => return Err(err),
                    }
                }
                std::thread::sleep(Duration::from_micros(100));
            }
        }

        fn forget(&mut self, tid: u32) {
            self.threads.remove(&tid);
            if self.job.is_some_and(|job| job.tid == tid) {
                self.job = None;
            }
            if self.selected == Some(tid) {
                self.selected = None;
            }
        }

        /// Let all threads run, except one that steps.
        fn release(&mut self) -> Done {
            self.held = false;
            let steps = self
                .job
                .filter(|job| matches!(job.phase, Phase::Step { .. }))
                .map(|job| job.tid);
            let threads: Vec<u32> = self.threads.keys().copied().collect();
            for tid in threads.into_iter().filter(|tid| Some(*tid) != steps) {
                self.resume(tid, false)?;
            }
            Ok(())
        }

        fn resume(&mut self, tid: u32, step: bool) -> Done {
            let Some(mut thread) = self.threads.get(&tid).copied().filter(|t| t.stopped) else {
                return Ok(());
            };
            let resumed = (|| {
                if thread.plan != self.plan {
                    self.program(tid, thread.own)?;
                }
                if thread.group {
                    return ptrace_listen(tid);
                }
                if let Some(at) = thread.reported {
                    let mut regs = ptrace_getregs(tid)?;
                    if regs.rip == at {
                        regs.eflags |= EFLAGS_RF;
                        ptrace_setregs(tid, &regs)?;
                    }
                }
                if step {
                    ptrace_singlestep(tid, thread.signal)
                } else {
                    ptrace_cont(tid, thread.signal)
                }
            })();
            if unless_gone(resumed)?.is_none() {
                // Its end arrives as an event.
                thread.stopped = false;
            } else {
                thread = Thread {
                    plan: self.plan,
                    own: thread.own,
                    stepping: step && !thread.group,
                    ..Thread::default()
                };
            }
            self.threads.insert(tid, thread);
            Ok(())
        }

        fn program(&self, tid: u32, own: Option<u64>) -> Done {
            let shared = self.breakpoints.iter().map(|(at, _)| *at);
            let mut slots = [None; SLOTS];
            for (slot, at) in slots.iter_mut().zip(shared) {
                *slot = Some(at);
            }
            slots[SLOTS - 1] = own.or(self.cursor);
            ptrace_set_debugreg(tid, 7, 0)?;
            let mut control = 0;
            for (slot, at) in slots.into_iter().enumerate() {
                ptrace_set_debugreg(tid, slot, at.unwrap_or(0))?;
                if at.is_some() {
                    control |= encode_dr7(slot as u8, WatchKind::Execute, WatchSize::Byte1)?;
                }
            }
            ptrace_set_debugreg(tid, 6, 0)?;
            ptrace_set_debugreg(tid, 7, control)
        }

        fn set_own(&mut self, tid: u32, at: Option<u64>) {
            if let Some(thread) = self.threads.get_mut(&tid)
                && thread.own != at
            {
                thread.own = at;
                // No version of the breakpoints, so they are written again.
                thread.plan = 0;
            }
        }

        fn pause(&mut self, tid: Option<u32>, reason: StopReason) -> Done {
            self.hold()?;
            if let Some(job) = self.job.take() {
                self.set_own(job.tid, None);
            }
            if self.cursor.take().is_some() {
                self.plan += 1;
            }
            let tid = tid
                .or(self.selected)
                .filter(|tid| self.threads.contains_key(tid))
                .or_else(|| self.threads.keys().next().copied());
            self.selected = tid;
            self.paused = Some(reason);
            self.revision += 1;
            if let Some(tid) = tid
                && reason != StopReason::Pause
            {
                let rip = unless_gone(ptrace_getregs(tid))?.map(|regs| regs.rip);
                if let Some(thread) = self.threads.get_mut(&tid) {
                    thread.reported = rip;
                }
            }
            Ok(())
        }

        fn begin(&mut self, goal: Goal) -> Done {
            let Some(tid) = self.selected.filter(|_| self.paused.is_some()) else {
                return Ok(());
            };
            let Some(regs) = unless_gone(ptrace_getregs(tid))? else {
                self.refused = Some("This thread cannot be stopped right now".into());
                return Ok(());
            };
            if let Some(thread) = self.threads.get_mut(&tid) {
                thread.reported = Some(regs.rip);
            }
            self.paused = None;
            self.job = Some(Job {
                tid,
                goal,
                depth: regs.rsp,
                phase: Phase::Step {
                    rip: regs.rip,
                    rsp: regs.rsp,
                    flow: Flow::Other,
                },
                since: Instant::now(),
            });
            self.step()
        }

        /// Run the next instruction of the thread that steps.
        fn step(&mut self) -> Done {
            let Some(mut job) = self.job else {
                return Ok(());
            };
            let Some(regs) = unless_gone(ptrace_getregs(job.tid))? else {
                return Ok(());
            };
            let thread = self.threads.get(&job.tid).copied().unwrap_or_default();
            if thread.signal != 0 && !thread.group {
                // Its handler runs first and usually comes back here.
                return self.until(regs.rip, regs.rsp, true);
            }
            let mut code = [0; MAX_INSTRUCTION as usize];
            // Less near the end of a mapping.
            let read = (1..=code.len())
                .rev()
                .find(|n| self.memory.read_exact_at(&mut code[..*n], regs.rip).is_ok())
                .unwrap_or(0);
            job.phase = Phase::Step {
                rip: regs.rip,
                rsp: regs.rsp,
                flow: flow(&code[..read], regs.cs != CS_32),
            };
            self.job = Some(job);
            self.resume(job.tid, true)
        }

        fn until(&mut self, at: u64, least: u64, again: bool) -> Done {
            let Some(job) = &mut self.job else {
                return Ok(());
            };
            job.phase = Phase::Until { at, least, again };
            let tid = job.tid;
            self.set_own(tid, Some(at));
            if let Some(thread) = self.threads.get_mut(&tid) {
                // It has to stop there even if that is where it is now. The
                // handler of a signal would bring the flag back.
                thread.reported = None;
                let cleared = ptrace_getregs(tid).and_then(|mut regs| {
                    regs.eflags &= !EFLAGS_RF;
                    ptrace_setregs(tid, &regs)
                });
                unless_gone(cleared)?;
            }
            if self.held {
                self.release()
            } else {
                self.resume(tid, false)
            }
        }

        /// The instruction of the current step has run.
        fn stepped(&mut self) -> Done {
            let Some(job) = self.job else {
                return Ok(());
            };
            let Phase::Step { rip, rsp, flow } = job.phase else {
                return Ok(());
            };
            let Some(regs) = unless_gone(ptrace_getregs(job.tid))? else {
                return Ok(());
            };
            match flow {
                Flow::PushFlags => {
                    // The flag of the step itself must not leak.
                    let word = ptrace_peekdata(job.tid, regs.rsp)?;
                    ptrace_pokedata(job.tid, regs.rsp, word & !TRAP_FLAG)?;
                }
                Flow::Call if job.goal != Goal::Into && regs.rsp < rsp => {
                    let width = if regs.cs == CS_32 { 4 } else { 8 };
                    let mut back = [0; 8];
                    let read = self.memory.read_exact_at(&mut back[..width], regs.rsp);
                    let back = u64::from_le_bytes(back);
                    let next = rip + 1..=rip + MAX_INSTRUCTION;
                    if read.is_ok() && back != regs.rip && next.contains(&back) {
                        let least = regs.rsp + width as u64;
                        return self.until(back, least, job.goal == Goal::Out);
                    }
                }
                Flow::Repeat if job.goal != Goal::Into && regs.rip == rip => return self.step(),
                Flow::Return if job.goal == Goal::Out && rsp >= job.depth => {
                    return self.pause(Some(job.tid), StopReason::Step);
                }
                _ => {}
            }
            if job.goal == Goal::Out {
                self.step()
            } else {
                self.pause(Some(job.tid), StopReason::Step)
            }
        }

        fn handle(&mut self, tid: u32, seen: Seen) -> Done {
            let job = self.job.filter(|job| job.tid == tid);
            if self.held && job.is_none() {
                return Ok(());
            }
            match (seen, job.map(|job| job.phase)) {
                (Seen::StepDone, _) => return self.stepped(),
                (Seen::Break(rip), phase) => {
                    if let Some(Phase::Until { at, least, again }) = phase
                        && at == rip
                    {
                        let rsp = unless_gone(ptrace_getregs(tid))?.map_or(0, |regs| regs.rsp);
                        if rsp >= least {
                            self.set_own(tid, None);
                            if !again {
                                return self.pause(Some(tid), StopReason::Step);
                            }
                            return self.step();
                        }
                    }
                    let known = self.breakpoints.iter_mut().find(|(at, _)| *at == rip);
                    if let Some((_, hits)) = known {
                        *hits += 1;
                        return self.pause(Some(tid), StopReason::Breakpoint);
                    }
                    if self.cursor == Some(rip) {
                        return self.pause(Some(tid), StopReason::Step);
                    }
                    // Of another call of the function, or removed meanwhile.
                    if let Some(thread) = self.threads.get_mut(&tid) {
                        thread.reported = Some(rip);
                    }
                    return self.resume(tid, matches!(phase, Some(Phase::Step { .. })));
                }
                (Seen::Nothing, Some(Phase::Step { rip, .. })) => {
                    let thread = self.threads.get(&tid).copied().unwrap_or_default();
                    if thread.group {
                        return self.pause(Some(tid), StopReason::Pause);
                    }
                    if thread.signal == 0 {
                        return self.resume(tid, true);
                    }
                    let Some(regs) = unless_gone(ptrace_getregs(tid))? else {
                        return Ok(());
                    };
                    // Wine answers system calls with a signal. Then the
                    // instruction has already run.
                    let out = job.is_some_and(|job| job.goal == Goal::Out);
                    return self.until(regs.rip, regs.rsp, out || regs.rip == rip);
                }
                (Seen::Nothing, _) => {}
            }
            self.resume(tid, false)
        }

        fn command(&mut self, command: DebugCommand) -> Done {
            self.refused = None;
            let paused = self.paused.is_some();
            match command {
                DebugCommand::Pause if !paused => self.pause(None, StopReason::Pause)?,
                DebugCommand::Continue if paused => {
                    self.paused = None;
                    self.release()?;
                }
                DebugCommand::RunTo(at) if paused => {
                    self.cursor = Some(at);
                    self.plan += 1;
                    self.paused = None;
                    self.release()?;
                }
                DebugCommand::StepInto => self.begin(Goal::Into)?,
                DebugCommand::StepOver => self.begin(Goal::Over)?,
                DebugCommand::StepOut => self.begin(Goal::Out)?,
                DebugCommand::SelectThread(tid) if paused => {
                    if self.threads.contains_key(&tid) {
                        self.selected = Some(tid);
                        self.revision += 1;
                    }
                }
                DebugCommand::SetRegister(register, value) if paused => {
                    if let Err(err) = self.set_register(register, value) {
                        self.refused = Some(err.to_string());
                    }
                    self.revision += 1;
                }
                DebugCommand::Breakpoints(wanted) => self.set_breakpoints(wanted)?,
                _ => {}
            }
            Ok(())
        }

        fn set_register(&self, register: DebugRegister, value: u64) -> Done {
            let tid = self.selected.ok_or(PtraceError::ProcessExited)?;
            let mut regs = ptrace_getregs(tid)?;
            let value = if regs.cs == CS_32 {
                value & 0xFFFF_FFFF
            } else {
                value
            };
            let place = match register {
                DebugRegister::InstructionPointer => {
                    // The kernel must not repeat a system call from there.
                    regs.orig_rax = u64::MAX;
                    regs.eflags &= !EFLAGS_RF;
                    &mut regs.rip
                }
                DebugRegister::Flags => &mut regs.eflags,
                DebugRegister::General(register) => match register {
                    GpReg::Rax => &mut regs.rax,
                    GpReg::Rbx => &mut regs.rbx,
                    GpReg::Rcx => &mut regs.rcx,
                    GpReg::Rdx => &mut regs.rdx,
                    GpReg::Rsi => &mut regs.rsi,
                    GpReg::Rdi => &mut regs.rdi,
                    GpReg::Rbp => &mut regs.rbp,
                    GpReg::Rsp => &mut regs.rsp,
                    GpReg::R8 => &mut regs.r8,
                    GpReg::R9 => &mut regs.r9,
                    GpReg::R10 => &mut regs.r10,
                    GpReg::R11 => &mut regs.r11,
                    GpReg::R12 => &mut regs.r12,
                    GpReg::R13 => &mut regs.r13,
                    GpReg::R14 => &mut regs.r14,
                    GpReg::R15 => &mut regs.r15,
                    _ => {
                        return Err(PtraceError::InvalidArgument(
                            "only full registers can be changed".into(),
                        ));
                    }
                },
            };
            *place = value;
            ptrace_setregs(tid, &regs)
        }

        fn set_breakpoints(&mut self, mut wanted: Vec<u64>) -> Done {
            wanted.sort_unstable();
            wanted.dedup();
            if wanted.len() > MAX_BREAKPOINTS || wanted.contains(&0) {
                self.refused = Some(format!(
                    "At most {MAX_BREAKPOINTS} breakpoints are possible"
                ));
                return Ok(());
            }
            let held = self.held;
            self.hold()?;
            let old = std::mem::take(&mut self.breakpoints);
            let hits = |at| old.iter().find(|(a, _)| *a == at).map_or(0, |(_, n)| *n);
            self.breakpoints = wanted.into_iter().map(|at| (at, hits(at))).collect();
            self.plan += 1;
            if !held {
                self.release()?;
            }
            // Go on with a step that this has interrupted.
            if let Some(job) = self.job
                && matches!(job.phase, Phase::Step { .. })
            {
                let thread = self.threads.get(&job.tid).copied().unwrap_or_default();
                if thread.step_done {
                    self.stepped()?;
                } else if thread.stopped {
                    self.handle(job.tid, Seen::Nothing)?;
                }
            }
            Ok(())
        }

        fn publish(&self, shared: &Mutex<DebugSnapshot>, error: Option<String>, active: bool) {
            let paused = self.paused.filter(|_| active);
            let registers = |tid: u32| ptrace_getregs(tid).ok();
            let threads = self.threads.iter().filter(|_| paused.is_some());
            let threads = threads
                .filter(|(_, thread)| thread.stopped)
                .filter_map(|(tid, _)| Some((*tid, registers(*tid)?.rip)))
                .map(|(tid, rip)| DebugThread { tid, rip })
                .collect();
            let snapshot = DebugSnapshot {
                paused,
                stepping: self.job.is_some(),
                tid: self.selected,
                registers: self
                    .selected
                    .filter(|_| paused.is_some())
                    .and_then(registers)
                    .map(|regs| registers_from_libc(&regs)),
                threads,
                breakpoints: self.breakpoints.clone(),
                revision: self.revision,
                active,
                error,
                refused: self.refused.clone(),
            };
            *shared.lock().unwrap_or_else(|e| e.into_inner()) = snapshot;
        }

        fn work(
            &mut self,
            commands: &mpsc::Receiver<DebugCommand>,
            shared: &Mutex<DebugSnapshot>,
            stopping: &dyn Fn() -> bool,
        ) -> Done {
            let mut sleep = MIN_SLEEP;
            let mut last = Instant::now();
            let mut published = Instant::now();
            let mut news = false;
            while !stopping() {
                if self.threads.is_empty() {
                    return Err(PtraceError::ProcessExited);
                }
                let mut changed = false;
                let tids: Vec<u32> = self.threads.keys().copied().collect();
                for tid in tids {
                    // Also those that are stopped may be killed.
                    match waitpid_tid_nohang(tid) {
                        Ok(WaitOutcome::StillRunning) => continue,
                        Ok(WaitOutcome::Exited) | Err(PtraceError::ProcessExited) => {
                            self.forget(tid);
                        }
                        Ok(WaitOutcome::Stopped(status)) => {
                            let seen = self.arrive(tid, status)?;
                            self.handle(tid, seen)?;
                        }
                        Err(err) => return Err(err),
                    }
                    last = Instant::now();
                    changed = true;
                }
                // It ended while the others were waiting for its step.
                if self.held && self.job.is_none() && self.paused.is_none() {
                    self.pause(None, StopReason::Pause)?;
                    changed = true;
                }
                if self.held && self.job.is_some_and(|job| job.since.elapsed() > ALONE) {
                    self.release()?;
                }
                let steps = self
                    .job
                    .is_some_and(|job| matches!(job.phase, Phase::Step { .. }));
                let command = if steps && last.elapsed() < SPIN {
                    std::thread::yield_now();
                    commands.try_recv().ok()
                } else {
                    sleep = if changed {
                        MIN_SLEEP
                    } else {
                        (sleep * 2).min(MAX_SLEEP)
                    };
                    commands.recv_timeout(sleep).ok()
                };
                if let Some(command) = command {
                    self.command(command)?;
                    last = Instant::now();
                    sleep = MIN_SLEEP;
                    changed = true;
                }
                news |= changed;
                // A long way out of a function takes many steps.
                let steps = self
                    .job
                    .is_some_and(|job| matches!(job.phase, Phase::Step { .. }));
                if news && (!steps || published.elapsed() > PUBLISH) {
                    self.publish(shared, None, true);
                    (news, published) = (false, Instant::now());
                }
            }
            Ok(())
        }
    }

    pub(super) fn run(
        pid: u32,
        commands: &mpsc::Receiver<DebugCommand>,
        shared: Arc<Mutex<DebugSnapshot>>,
        stop: &AtomicBool,
        ready: &mpsc::SyncSender<Done>,
    ) -> Done {
        // Dropped last, once every thread is detached.
        let _armed = crate::exit::Armed::new();
        let stopping = || stop.load(Ordering::Acquire) || crate::exit::leaving();
        let attached = File::open(format!("/proc/{pid}/mem"))
            .map_err(PtraceError::from_proc_io)
            .and_then(|memory| Ok((memory, initial_attach_and_arm(pid, &[], 0)?)));
        let (memory, tracked) = match attached {
            Ok(attached) => attached,
            Err(err) => {
                let _ = ready.send(Err(err));
                return Ok(());
            }
        };
        let threads = tracked.keys().map(|tid| (*tid, Thread::default()));
        let mut world = World {
            memory,
            threads: threads.collect(),
            held: false,
            plan: 1,
            breakpoints: Vec::new(),
            cursor: None,
            job: None,
            selected: Some(pid),
            paused: None,
            revision: 0,
            refused: None,
        };
        world.publish(&shared, None, true);
        let _ = ready.send(Ok(()));
        let worked = world.work(commands, &shared, &stopping);
        let detached = world.leave();
        let result = worked.and(detached);
        let error = result.as_ref().err().map(ToString::to_string);
        world.publish(&shared, error, false);
        result
    }

    impl World {
        fn leave(&mut self) -> Done {
            let held = self.hold();
            let threads = std::mem::take(&mut self.threads);
            let mut tracked: BTreeMap<u32, TrackedTid> = threads
                .into_iter()
                .map(|(tid, thread)| {
                    let thread = TrackedTid {
                        programmed: true,
                        stopped: thread.stopped,
                        pending_signal: thread.signal,
                        group_stopped: thread.group,
                        stepping: thread.stepping,
                    };
                    (tid, thread)
                })
                .collect();
            let detached = detach_all_cleanly(&mut tracked, SLOTS);
            match held {
                Err(PtraceError::ProcessExited | PtraceError::ProcessReplaced) => detached,
                held => held.and(detached),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instructions_that_change_the_flow_are_recognised() {
        for (code, wide, expected) in [
            (&[0xE8, 1, 0, 0, 0][..], true, Flow::Call),
            (&[0xFF, 0xD0], true, Flow::Call),
            (&[0x41, 0xFF, 0x54, 0x24, 8], true, Flow::Call),
            (&[0xFF, 0xE0], true, Flow::Other),
            // `inc ecx` in 32-bit code, a prefix in 64-bit code.
            (&[0x41, 0xC3], false, Flow::Other),
            (&[0x41, 0xC3], true, Flow::Return),
            (&[0xF3, 0xC3], true, Flow::Return),
            (&[0xC2, 8, 0], false, Flow::Return),
            (&[0x9C], true, Flow::PushFlags),
            (&[0xCC], true, Flow::Trap),
            (&[0xF3, 0x48, 0xA5], true, Flow::Repeat),
            (&[0x48, 0xA5], true, Flow::Other),
            (&[], true, Flow::Other),
        ] {
            assert_eq!(flow(code, wide), expected, "{code:02X?}");
        }
    }
}
