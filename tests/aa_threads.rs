//! `createThread` in a native Linux process.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use cheat_star::{
    compat::{AaResult, run_aa_script_session},
    scan::{AccessError, Process, Session, WritePolicy},
};
use std::{
    collections::BTreeMap,
    process::{Child, Command},
    thread::sleep,
    time::{Duration, Instant},
};

struct Game {
    child: Child,
    session: Session,
    symbols: BTreeMap<String, u64>,
}

impl Game {
    fn start(seconds: &str) -> Self {
        Self::launch(Command::new("sleep").arg(seconds))
    }

    fn launch(command: &mut Command) -> Self {
        let child = command.spawn().unwrap();
        // Let the dynamic loader finish.
        sleep(Duration::from_millis(100));
        let process = Process::list().unwrap().into_iter();
        let process = process.into_iter().find(|p| p.pid == child.id()).unwrap();
        Self {
            child,
            session: process.attach_writable().unwrap(),
            symbols: BTreeMap::new(),
        }
    }

    fn run(&mut self, script: &str, enable: bool) -> anyhow::Result<AaResult> {
        run_aa_script_session(
            &self.session,
            script,
            enable,
            WritePolicy::CodePatch,
            &mut self.symbols,
        )
    }

    fn word(&self, at: u64) -> u32 {
        let bytes = self.session.read_bytes(at, 4).unwrap();
        u32::from_le_bytes(bytes.try_into().unwrap())
    }

    fn wait(&self, at: u64, value: u32) {
        let limit = Instant::now() + Duration::from_secs(3);
        while self.word(at) != value {
            assert!(
                Instant::now() < limit,
                "{} instead of {value}",
                self.word(at)
            );
            sleep(Duration::from_millis(5));
        }
    }

    fn threads(&self) -> usize {
        let tasks = format!("/proc/{}/task", self.child.id());
        std::fs::read_dir(tasks).unwrap().count()
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const LOOP: &str = "[ENABLE]
alloc(mem,1000)
label(worker)
label(again)
label(ready)
label(stop)
mem:
worker:
push rbx
mov dword ptr [ready],1
again:
pause
cmp dword ptr [stop],0
je again
pop rbx
ret
ready:
dd 0
stop:
dd 0
registersymbol(stop)
registersymbol(ready)
CreateThread(worker)
[DISABLE]
STOP
unregistersymbol(stop)
unregistersymbol(ready)
dealloc(mem)
";

#[test]
fn threads_run_stop_and_leave_the_game_intact() {
    let mut game = Game::start("2");
    let script = LOOP.replace("STOP", "stop:\ndd 1");
    for _ in 0..3 {
        let ready = game.run(&script, true).unwrap().symbols["ready"];
        game.wait(ready, 1);
        assert_eq!(game.threads(), 2);
        assert_eq!(game.run(&script, false).unwrap().deallocated, ["mem"]);
        assert_eq!(game.threads(), 1);
    }
    assert!(game.child.wait().unwrap().success());
}

#[test]
fn code_of_a_running_thread_is_never_freed() {
    let mut game = Game::start("20");
    let script = LOOP.replace("STOP", "");
    let started = game.run(&script, true).unwrap();
    game.wait(started.symbols["ready"], 1);
    let err = game.run(&script, false).unwrap_err();
    assert!(
        matches!(err.downcast_ref(), Some(AccessError::Busy(_))),
        "{err:#}"
    );
    assert_eq!(game.threads(), 2);
    assert_eq!(game.word(started.symbols["ready"]), 1);
}

#[test]
fn a_thread_that_cannot_start_undoes_the_script() {
    let mut game = Game::start("20");
    let caves = game.session.remote_allocations().len();
    let base = game.session.module("sleep").unwrap().base;
    let before = game.session.read_bytes(base, 16).unwrap();
    // The first page of a program holds its header, not code.
    let script =
        format!("[ENABLE]\nalloc(mem,100)\nmem:\nret\ncreatethread({base:X})\n[DISABLE]\n");
    let err = game.run(&script, true).unwrap_err();
    assert!(format!("{err:#}").contains("not executable"), "{err:#}");
    assert_eq!(game.session.remote_allocations().len(), caves);
    assert_eq!(game.session.read_bytes(base, 16).unwrap(), before);
    assert_eq!(game.threads(), 1);
}

/// A signal can arrive at any point while the thread is created. The script is
/// then active or undone, but never frees memory that a thread uses.
#[test]
fn signals_during_creation_do_not_break_the_game() {
    let mut game = Game::launch(Command::new("python3").args([
        "-c",
        "import signal, time
signal.signal(signal.SIGALRM, lambda *_: None)
signal.setitimer(signal.ITIMER_REAL, 0.01, 0.01)
end = time.time() + 30
while time.time() < end: pass",
    ]));
    sleep(Duration::from_millis(300));
    let script = LOOP.replace("STOP", "stop:\ndd 1");
    let (mut started, limit) = (0, Instant::now() + Duration::from_secs(10));
    for _ in 0..60 {
        if Instant::now() + Duration::from_secs(6) > limit {
            break;
        }
        if let Ok(result) = game.run(&script, true) {
            started += 1;
            game.wait(result.symbols["ready"], 1);
            while game.run(&script, false).is_err() {
                assert!(Instant::now() < limit);
            }
        }
        assert!(game.child.try_wait().unwrap().is_none(), "the game crashed");
    }
    eprintln!("{started} threads started");
    assert!(started > 0);
    assert_eq!(game.threads(), 1);
}

/// Tables pause a game, enable a script and let the game continue.
#[test]
fn scripts_work_in_a_paused_game() {
    let mut game = Game::start("20");
    let state = |game: &Game| {
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", game.child.id())).unwrap();
        stat.rsplit_once(") ").unwrap().1.chars().next().unwrap()
    };
    let script = "[ENABLE]\nalloc(mem,1000)\nmem:\ndd 7\n[DISABLE]\ndealloc(mem)";
    for _ in 0..5 {
        game.session.pause().unwrap();
        let mem = game.run(script, true).unwrap().symbols["mem"];
        assert_eq!(game.word(mem), 7);
        assert_eq!(game.run(script, false).unwrap().deallocated, ["mem"]);
        sleep(Duration::from_millis(20));
        assert_eq!(state(&game), 'T');
        game.session.unpause().unwrap();
        sleep(Duration::from_millis(20));
        assert_eq!(state(&game), 'S');
    }
}
