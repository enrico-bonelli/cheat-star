//! Optional, read-only smoke tests against the Windows fixture we just started.
#![cfg(target_os = "linux")]
use cheat_star::{
    Table,
    scan::{Process, Progress, Request},
};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};

fn replay(mut cmd: Command) {
    let exe = std::env::var("SCORE_EXE").unwrap();
    let path = format!("Z:{}", exe.replace('/', "\\"));
    let mut child = cmd
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut read = || {
        let mut line = String::new();
        assert_ne!(
            output.read_line(&mut line).unwrap(),
            0,
            "fixture exited early"
        );
        u64::from_str_radix(line.trim(), 16).unwrap()
    };
    let score = read();
    let root = read();
    // Wine can insert start.exe for WoW64. Match the private per-run
    // image path, never a process name alone or the launcher PID.
    let processes: Vec<_> = Process::list()
        .unwrap()
        .into_iter()
        .filter(|p| {
            (p.pid == child.id() || p.name.starts_with("cs-score"))
                && fs::read_to_string(format!("/proc/{}/maps", p.pid))
                    .is_ok_and(|maps| maps.lines().any(|line| line.ends_with(&exe)))
        })
        .collect();
    eprintln!("Windows fixture {processes:?}");
    assert_eq!(processes.len(), 1);
    let session = processes[0].attach().unwrap();
    let width = if exe.ends_with("32.exe") { 4 } else { 8 };
    assert_eq!(session.pointer_width().unwrap(), width);
    eprintln!("Verified {}-bit pointer width", 8 * width);
    let table=Table::parse(format!("<CheatTable><CheatEntries><CheatEntry><ID>41</ID><VariableType>4 Bytes</VariableType><Address>[{root:X}]</Address></CheatEntry></CheatEntries></CheatTable>")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("score.CT");
    table.save_copy(&path).unwrap();
    let watch = Table::open(&path).unwrap().watch(0).unwrap();
    let progress = Progress::default();
    let request = |option| Request {
        range: score..score + 4,
        option,
        vartype: 2,
        low: "40".into(),
        ..Default::default()
    };
    for _ in 0..2 {
        let mut hits = session.query(request(1), None, &progress).unwrap();
        assert_eq!(hits.rows[0].value, "40");
        for (command, value, option) in [(b'+', 42, 5), (b'-', 40, 7)] {
            child.stdin.as_mut().unwrap().write_all(&[command]).unwrap();
            assert_eq!(read(), value);
            hits = session
                .query(request(option), Some(&hits), &progress)
                .unwrap();
            assert_eq!(hits.rows.len(), 1);
            assert_eq!(hits.rows[0].address, score);
            assert_eq!(hits.rows[0].value, value.to_string());
            let reading = session
                .observe(&[&watch], &Default::default())
                .unwrap()
                .remove(0)
                .unwrap();
            assert_eq!(
                (reading.location, reading.value),
                (score, value.to_string())
            );
        }
    }
    child.stdin.take().unwrap().write_all(b"q").unwrap();
    assert!(child.wait().unwrap().success());
    assert!(session.observe(&[&watch], &Default::default()).is_err());
}
#[test]
#[ignore = "packaging/windows-check.sh wine"]
fn wine_score() {
    replay(Command::new("wine"));
}
#[test]
#[ignore = "packaging/windows-check.sh proton"]
fn proton_score() {
    // Use the Proton prefix and its own x64 loader directly, so the test
    // remains the parent of the PE process under Linux ptrace_scope=1.
    let files = std::path::PathBuf::from(std::env::var_os("PROTON").unwrap())
        .parent()
        .unwrap()
        .join("files");
    let prefix =
        std::path::PathBuf::from(std::env::var_os("STEAM_COMPAT_DATA_PATH").unwrap()).join("pfx");
    let loader = files.join("lib/wine/x86_64-unix");
    let mut cmd = Command::new(loader.join("wine-preloader"));
    cmd.arg(loader.join("wine"))
        .env("WINELOADERNOEXEC", "1")
        .env("WINEPREFIX", prefix)
        .env("WINESERVER", files.join("bin/wineserver"));
    replay(cmd);
}
