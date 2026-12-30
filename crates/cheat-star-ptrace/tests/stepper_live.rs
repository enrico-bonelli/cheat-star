//! The debugger against a real child process with several threads.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

use cheat_star_ptrace::{
    DebugCommand, DebugRegister, DebugSnapshot, Debugger, GpReg, PtraceError, StopReason,
};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::FileExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const HELPER: &str = "CHEAT_STAR_STEPPER_HELPER";

/// `work(counter, wait)`.
const WORK: &[u8] = &[
    0x53, //                   00 push rbx
    0x48, 0x89, 0xFB, //       01 mov rbx, rdi
    0xE8, 0x17, 0, 0, 0, //    04 call 20
    0xFF, 0x03, //             09 inc dword [rbx]
    0x9C, //                   0B pushf
    0x58, //                   0C pop rax
    0xFF, 0xD6, //             0D call rsi
    0x5B, //                   0F pop rbx
    0xC3, //                   10 ret
];
const COUNT: &[u8] = &[
    0x31, 0xC9, //                20 xor ecx, ecx
    0x83, 0xC1, 0x01, //          22 add ecx, 1
    0x81, 0xF9, 0xE8, 3, 0, 0, // 25 cmp ecx, 1000
    0x75, 0xF5, //                2B jne 22
    0xC3, //                      2D ret
];

static WORKED: AtomicU32 = AtomicU32::new(0);
static ELSEWHERE: AtomicU32 = AtomicU32::new(0);
static ALARMS: AtomicU32 = AtomicU32::new(0);
type Partner = (mpsc::Sender<()>, mpsc::Receiver<()>);
static PARTNER: Mutex<Option<Partner>> = Mutex::new(None);

/// Returns only after another thread has run.
extern "C" fn wait_for_the_other_thread() {
    let partner = PARTNER.lock().unwrap();
    let (ask, answer) = partner.as_ref().unwrap();
    ask.send(()).unwrap();
    answer.recv().unwrap();
}

extern "C" fn alarm(_: libc::c_int) {
    ALARMS.fetch_add(1, SeqCst);
}

#[test]
fn helper() {
    let Ok(mode) = std::env::var(HELPER) else {
        return;
    };
    // SAFETY: a new anonymous mapping has no requirements.
    let page = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            4096,
            libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    assert_ne!(page, libc::MAP_FAILED);
    let page = page.cast::<u8>();
    // SAFETY: both pieces of code fit into the new page.
    unsafe {
        std::ptr::copy_nonoverlapping(WORK.as_ptr(), page, WORK.len());
        std::ptr::copy_nonoverlapping(COUNT.as_ptr(), page.add(0x20), COUNT.len());
    }
    // SAFETY: the page holds a function with this signature.
    let work: extern "C" fn(*mut u32, extern "C" fn()) = unsafe { std::mem::transmute(page) };

    let (ask, asked) = mpsc::channel::<()>();
    let (reply, answer) = mpsc::channel();
    *PARTNER.lock().unwrap() = Some((ask, answer));
    thread::spawn(move || {
        while asked.recv().is_ok() {
            reply.send(()).unwrap();
        }
    });
    let busy = mode == "busy";
    thread::spawn(move || {
        loop {
            ELSEWHERE.fetch_add(1, SeqCst);
            thread::sleep(Duration::from_micros(200));
            if busy {
                thread::spawn(|| ()).join().unwrap();
            }
        }
    });
    if busy {
        let every = libc::timeval {
            tv_sec: 0,
            tv_usec: 700,
        };
        let timer = libc::itimerval {
            it_interval: every,
            it_value: every,
        };
        // SAFETY: the handler only changes an atomic number.
        unsafe {
            libc::signal(libc::SIGALRM, alarm as *const () as usize);
            libc::setitimer(libc::ITIMER_REAL, &timer, std::ptr::null_mut());
        }
    }
    let mut out = std::io::stdout();
    let at = |counter: &AtomicU32| counter.as_ptr() as usize;
    writeln!(
        out,
        "READY {} {} {}",
        page as usize,
        at(&WORKED),
        at(&ELSEWHERE)
    )
    .unwrap();
    thread::spawn(|| {
        let mut end = [0];
        let _ = std::io::stdin().read(&mut end);
        println!("ENDS {}", ALARMS.load(SeqCst));
        std::process::exit(0);
    });
    loop {
        work(WORKED.as_ptr(), wait_for_the_other_thread);
        thread::sleep(Duration::from_micros(300));
    }
}

struct Game {
    child: Child,
    output: BufReader<std::process::ChildStdout>,
    memory: File,
    code: u64,
    worked: u64,
    elsewhere: u64,
}

impl Game {
    fn start(mode: &str) -> Self {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["helper", "--exact", "--nocapture"])
            .env(HELPER, mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let numbers: Vec<u64> = loop {
            let mut line = String::new();
            assert_ne!(output.read_line(&mut line).unwrap(), 0);
            if let Some((_, numbers)) = line.split_once("READY ") {
                break numbers
                    .split_whitespace()
                    .map(|n| n.parse().unwrap())
                    .collect();
            }
        };
        let memory = File::open(format!("/proc/{}/mem", child.id())).unwrap();
        Self {
            child,
            output,
            memory,
            code: numbers[0],
            worked: numbers[1],
            elsewhere: numbers[2],
        }
    }

    fn debug(&self) -> Debugger {
        Debugger::start(self.child.id()).unwrap()
    }

    fn read(&self, at: u64) -> u32 {
        let mut bytes = [0; 4];
        self.memory.read_exact_at(&mut bytes, at).unwrap();
        u32::from_le_bytes(bytes)
    }

    fn moves(&self, at: u64) -> bool {
        let before = self.read(at);
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(2) {
            if self.read(at) != before {
                return true;
            }
            thread::sleep(Duration::from_millis(1));
        }
        false
    }

    /// It must still work and end by itself.
    fn finish(mut self) {
        assert!(self.moves(self.worked) && self.moves(self.elsewhere));
        drop(self.child.stdin.take());
        let mut rest = String::new();
        self.output.read_to_string(&mut rest).unwrap();
        assert!(rest.contains("ENDS"), "{rest}");
        assert!(self.child.wait().unwrap().success());
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn wait(debugger: &Debugger, wanted: impl Fn(&DebugSnapshot) -> bool) -> DebugSnapshot {
    let started = Instant::now();
    loop {
        let now = debugger.snapshot();
        if wanted(&now) {
            return now;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "{now:?}");
        thread::sleep(Duration::from_micros(200));
    }
}

/// Send a command and wait for the next pause.
fn go(debugger: &Debugger, command: DebugCommand) -> DebugSnapshot {
    let before = debugger.snapshot().revision;
    debugger.send(command);
    let now = wait(debugger, |now| {
        now.revision > before && now.paused.is_some()
    });
    assert_eq!(now.refused, None);
    now
}

fn at(snapshot: &DebugSnapshot) -> u64 {
    snapshot.registers.unwrap().rip
}

#[test]
fn a_function_is_followed_step_by_step() {
    use DebugCommand::*;
    let game = Game::start("calm");
    let code = game.code;
    let mut debugger = game.debug();
    assert!(matches!(
        Debugger::start(game.child.id()),
        Err(PtraceError::Busy(_))
    ));
    let first = go(&debugger, Breakpoints(vec![code]));
    assert_eq!(first.paused, Some(StopReason::Breakpoint));
    assert_eq!((at(&first), first.breakpoints[0]), (code, (code, 1)));
    assert!(first.threads.len() >= 4, "{first:?}");
    // Everything else waits as well.
    let elsewhere = game.read(game.elsewhere);
    thread::sleep(Duration::from_millis(30));
    assert_eq!(game.read(game.elsewhere), elsewhere);

    for place in [0x01, 0x04, 0x20, 0x22] {
        assert_eq!(at(&go(&debugger, StepInto)), code + place);
    }
    let back = go(&debugger, StepOut);
    assert_eq!((back.paused, at(&back)), (Some(StopReason::Step), code + 9));
    assert_eq!(back.registers.unwrap().rcx, 1000);
    let worked = game.read(game.worked);
    assert_eq!(at(&go(&debugger, StepOver)), code + 0x0B);
    assert_eq!(game.read(game.worked), worked + 1);
    // The flags that the program saves do not show the debugger.
    let pushed = go(&debugger, StepInto).registers.unwrap();
    assert_eq!(game.read(pushed.rsp) & 0x100, 0);
    // The called function needs another thread to go on.
    assert_eq!(at(&go(&debugger, StepOver)), code + 0x0D);
    assert_eq!(at(&go(&debugger, StepOver)), code + 0x0F);

    // Each round stops here once.
    let second = go(&debugger, Continue);
    assert_eq!((at(&second), second.breakpoints[0].1), (code, 2));
    assert_eq!(game.read(game.worked), worked + 1);
    // Over a whole function at once, and out of it.
    assert_eq!(at(&go(&debugger, RunTo(code + 4))), code + 4);
    assert_eq!(at(&go(&debugger, StepOver)), code + 9);
    // Leave out the instruction that counts.
    let rip = DebugRegister::InstructionPointer;
    assert_eq!(
        at(&go(&debugger, SetRegister(rip, code + 0x0B))),
        code + 0x0B
    );
    let rcx = DebugRegister::General(GpReg::Rcx);
    let changed = go(&debugger, SetRegister(rcx, 77));
    assert_eq!(changed.registers.unwrap().rcx, 77);
    let outside = at(&go(&debugger, StepOut));
    assert!(!(code..code + 4096).contains(&outside));
    assert_eq!(game.read(game.worked), worked + 1);

    debugger.send(Breakpoints(vec![1, 2, 3, 4]));
    let refused = wait(&debugger, |now| now.refused.is_some());
    assert_eq!(refused.breakpoints.len(), 1);
    debugger.send(Breakpoints(vec![]));
    debugger.send(Continue);
    assert!(game.moves(game.worked) && game.moves(game.elsewhere));
    let paused = go(&debugger, Pause);
    assert_eq!(paused.paused, Some(StopReason::Pause));
    assert!(!paused.threads.is_empty());
    debugger.stop().unwrap();
    assert!(!debugger.snapshot().active);
    game.finish();
}

#[test]
fn a_breakpoint_inside_a_called_function_ends_the_step() {
    use DebugCommand::*;
    let game = Game::start("calm");
    let code = game.code;
    let debugger = game.debug();
    go(&debugger, Breakpoints(vec![code + 4]));
    debugger.send(Breakpoints(vec![code + 4, code + 0x2D]));
    let inside = go(&debugger, StepOver);
    assert_eq!(at(&inside), code + 0x2D);
    assert_eq!(inside.paused, Some(StopReason::Breakpoint));
    drop(debugger);
    game.finish();
}

#[test]
fn signals_and_new_threads_do_not_disturb_steps() {
    use DebugCommand::*;
    let game = Game::start("busy");
    let code = game.code;
    for round in 0..12 {
        let mut debugger = game.debug();
        go(&debugger, Breakpoints(vec![code]));
        for _ in 0..5 {
            let mut places = vec![at(&debugger.snapshot())];
            while places.len() < 8 {
                places.push(at(&go(&debugger, StepOver)));
            }
            let expected = [0, 1, 4, 9, 0x0B, 0x0C, 0x0D, 0x0F].map(|n| code + n);
            assert_eq!(places, expected, "round {round}");
            assert_eq!(at(&go(&debugger, Continue)), code);
        }
        // Leave in the middle of something.
        debugger.send([StepInto, StepOut, Continue, Pause][round % 4].clone());
        thread::sleep(Duration::from_micros(150 * round as u64));
        debugger.stop().unwrap();
        assert!(game.moves(game.worked), "round {round}");
    }
    game.finish();
}

#[test]
fn the_end_of_the_game_is_noticed_while_it_is_paused() {
    let mut game = Game::start("calm");
    let debugger = game.debug();
    go(&debugger, DebugCommand::Breakpoints(vec![game.code]));
    game.child.kill().unwrap();
    let over = wait(&debugger, |now| !now.active);
    assert!(over.error.is_some() && over.paused.is_none());
}
