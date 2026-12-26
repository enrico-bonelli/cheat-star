//! A target must outlive a tracer that dies with a hardware watchpoint armed.
//!
//! This binary re-executes itself as the tracer, which starts the target as its
//! own child (compatible with Yama `ptrace_scope = 1`).
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use cheat_star_ptrace::{HwWatcher, WatchConfig, WatchKind, WatchSize};
use std::io::{BufRead, BufReader};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitStatus, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

const ROLE: &str = "CHEAT_STAR_EXIT_ROLE";

fn reexec(test: &str, role: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([test, "--exact", "--nocapture"])
        .env(ROLE, role)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}

/// The value after `key=` on the first line that has one.
fn field(output: impl std::io::Read, key: &str) -> String {
    for line in BufReader::new(output).lines() {
        let line = line.unwrap();
        if let Some((_, value)) = line.split_once(&format!("{key}=")) {
            return value.trim().to_owned();
        }
    }
    panic!("missing {key}");
}

fn signal(pid: u32, signal: i32) {
    // SAFETY: `kill` has no memory preconditions.
    assert_eq!(unsafe { libc::kill(pid as i32, signal) }, 0);
}

fn alive(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| {
            stat.rsplit_once(") ")
                .map(|(_, rest)| !rest.starts_with(['Z', 'X']))
        })
        .unwrap_or(false)
}

/// Writes the watched value all the time, for at most twenty seconds.
#[test]
fn role_target() {
    if std::env::var(ROLE).as_deref() != Ok("target") {
        return;
    }
    let value = Box::leak(Box::new(0u32));
    println!("address={:x}", std::ptr::from_mut(value) as usize);
    let end = Instant::now() + Duration::from_secs(20);
    let mut n = 0;
    while Instant::now() < end {
        n += 1;
        // SAFETY: `value` is a leaked, exclusively owned allocation.
        unsafe { std::ptr::write_volatile(value, n) };
        sleep(Duration::from_micros(50));
    }
}

// The target must outlive this process, so nobody here waits for it.
#[allow(clippy::zombie_processes)]
#[test]
fn role_tracer() {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    let Some(end) = role.strip_prefix("tracer-") else {
        return;
    };
    // Non-interactive shells and CI runners often inherit `SIGHUP = SIG_IGN`;
    // reset termination signals to default so `handle_if_default` installs them.
    for sig in [libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGTERM] {
        // SAFETY: `SIG_DFL` is a valid disposition for termination signals.
        unsafe {
            libc::signal(sig, libc::SIG_DFL);
        }
    }
    let mut target = reexec("role_target", "target").spawn().unwrap();
    let address = field(target.stdout.take().unwrap(), "address");
    let watcher = HwWatcher::start(
        target.id(),
        WatchConfig {
            address: u64::from_str_radix(&address, 16).unwrap(),
            kind: WatchKind::Write,
            size: WatchSize::Byte4,
            max_unique_rips: 4,
        },
    )
    .unwrap();
    while watcher.hits().total_hits == 0 {
        sleep(Duration::from_millis(1));
    }
    println!("pid={}", target.id());
    match end {
        "exit" => std::process::exit(7),
        "abort" => std::process::abort(),
        // SAFETY: deliberately crashes this helper process.
        "fault" => unsafe { std::ptr::write_volatile(std::ptr::without_provenance_mut(8), 1u8) },
        _ => sleep(Duration::from_secs(20)),
    }
}

/// Runs a tracer that ends as `end` says and returns how it ended.
fn end_tracer(end: &str, send: Option<i32>) -> ExitStatus {
    let mut tracer = reexec("role_tracer", &format!("tracer-{end}"))
        .spawn()
        .unwrap();
    let pid: u32 = field(tracer.stdout.take().unwrap(), "pid").parse().unwrap();
    if let Some(number) = send {
        signal(tracer.id(), number);
    }
    let status = tracer.wait().unwrap();
    // Thousands of writes would hit a register left armed.
    sleep(Duration::from_millis(300));
    let survived = alive(pid);
    if survived {
        signal(pid, libc::SIGKILL);
    }
    assert!(
        survived,
        "the target died with its tracer ({end}, {send:?})"
    );
    status
}

#[test]
fn target_survives_termination_requests() {
    for number in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
        assert_eq!(end_tracer("wait", Some(number)).signal(), Some(number));
    }
}

#[test]
fn target_survives_process_exit() {
    assert_eq!(end_tracer("exit", None).code(), Some(7));
}

#[test]
fn target_survives_crashes() {
    assert_eq!(end_tracer("abort", None).signal(), Some(libc::SIGABRT));
    assert_eq!(end_tracer("fault", None).signal(), Some(libc::SIGSEGV));
}
