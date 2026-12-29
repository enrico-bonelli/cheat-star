use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

struct Interactive {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl Interactive {
    /// Find the score of a fixture that has only just been launched. Its data
    /// may not be mapped yet, so an empty first scan is repeated.
    fn first_score(&mut self) -> Value {
        for _ in 0..50 {
            let first = self.call(json!({"op":"first","kind":"I32","value":"713942875"}));
            if first["count"].as_u64().is_some_and(|n| n >= 1) {
                return first;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("the launched fixture never showed its score");
    }

    fn start(mut command: Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            stdin,
            stdout,
        }
    }

    fn call(&mut self, request: Value) -> Value {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{request}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        assert_ne!(
            self.stdout.read_line(&mut line).unwrap(),
            0,
            "unexpected EOF from session"
        );
        serde_json::from_str(&line).unwrap()
    }

    fn finish(mut self) {
        drop(self.stdin.take());
        let status = self.child.wait().unwrap();
        assert!(status.success(), "session exited with {status}");
    }
}

impl Drop for Interactive {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn replay(mut command: Command, requests: Vec<Value>) -> Vec<Value> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for req in &requests {
        writeln!(input, "{req}").unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lines = String::from_utf8(output.stdout).unwrap();
    let replies: Vec<_> = lines
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(replies.len(), requests.len());
    replies
}

#[test]
fn failed_commands_preserve_snapshot_document_and_original() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saved.CT");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.args(["--session", "--image", "tests/fixtures/bytes.json"]);
    let r = replay(
        cmd,
        vec![
            json!({"op":"first","kind":"I32","value":"40"}),
            json!({"op":"next","filter":"exact","value":"oops"}),
            json!({"op":"next","filter":"unchanged"}),
            json!({"op":"add","row":0,"name":"Score"}),
            json!({"op":"watch","entry":0}),
            json!({"op":"open","path":"tests/fixtures/group.xml"}),
            json!({"op":"query","request":{"range":{"start":4096,"end":4100},"vartype":8,"option":1,"low":"A? 71 ?? C4"}}),
            json!({"op":"disconnect"}),
            json!({"op":"watch","entry":0}),
            json!({"op":"save","path":path}),
            json!({"op":"save","path":path}),
            json!({"op":"open","path":path}),
            json!({"op":"quit"}),
        ],
    );
    for i in [1, 5, 8, 10] {
        assert!(r[i]["error"].is_string(), "{r:?}");
    }
    assert_eq!(r[0]["rows"], r[2]["rows"]);
    assert_eq!(
        r[4],
        json!({"context":"image","address":4100,"value":"40","editable":"40"})
    );
    assert_eq!(r[6]["matches"][0]["address"], 4096);
    assert_eq!(r[9]["saved"], true);
    assert_eq!(r[11]["entries"], 1);
    assert_eq!(
        cheat_star::Table::open(&path).unwrap().entries[0]
            .description
            .value,
        "Score"
    );
}

#[test]
fn cli_linux_session_reads_only_its_own_child() {
    // exec preserves the parent PID under Linux Yama. Keep the fixture's
    // input open until the session exits, then EOF terminates the child.
    let mut command = Command::new("python3");
    command.args([
        "-c",
        r#"
import os, subprocess, sys
child = subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
assert child.stdout.readline()
os.set_inheritable(child.stdin.fileno(), True)
os.execv(sys.argv[2], [sys.argv[2], "--session", "--pid", str(child.pid)])
"#,
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
        env!("CARGO_BIN_EXE_cheat-star"),
    ]);
    let r = replay(
        command,
        vec![
            json!({"op":"first","kind":"I32","value":"713942875"}),
            json!({"op":"next","filter":"unchanged"}),
            json!({"op":"add","row":0,"name":"Score"}),
            json!({"op":"watch","entry":0}),
            json!({"op":"disconnect"}),
        ],
    );
    assert_eq!(r[3]["context"], "linux", "{r:?}");
    assert_eq!(r[3]["value"], "713942875");
    assert_eq!(r[3]["address"], r[1]["rows"][0]["address"]);
}

#[test]
fn capabilities_explain_requirements_without_running_scripts() {
    let output = Command::new(env!("CARGO_BIN_EXE_cheat-star"))
        .args(["--capabilities", "tests/fixtures/bytes.xml"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["version"], env!("CARGO_PKG_VERSION"));
    for row in result["entries"].as_array().unwrap() {
        assert_eq!(row["capability"]["status"], "image");
    }
}

#[test]
fn reconnect_replaces_only_the_session_and_verifies_image_chains() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("before.json");
    let other = dir.path().join("after.json");
    for (file, pointer) in [(&path, "00 20 00 00"), (&other, "00 30 00 00")] {
        std::fs::write(
            file,
            json!({"pointer_size":4,"segments":[
                {"address":"1000","bytes":pointer},{"address":"1004","bytes":"00 20 00 00"},
                {"address":"2000","bytes":"28 00 00 00"},{"address":"3000","bytes":"2A 00 00 00"}
            ]})
            .to_string(),
        )
        .unwrap();
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.args(["--session", "--image"]).arg(&path);
    let r = replay(
        cmd,
        vec![
            json!({"op":"first","kind":"I32","value":"40"}),
            json!({"op":"add","row":0,"name":"Value"}),
            json!({"op":"connect","pid":0}),
            json!({"op":"status"}),
            json!({"op":"chains","roots":[4096,4100],"target":8192,"other":other,"moved":12288,"depth":2}),
            json!({"op":"disconnect"}),
            json!({"op":"connect","image":other}),
            json!({"op":"next","filter":"changed"}),
            json!({"op":"first","kind":"I32","value":"42"}),
            json!({"op":"save","path":dir.path().join("copy.CT")}),
        ],
    );
    assert_eq!(r[2]["code"], "closed");
    assert_eq!(r[3]["snapshot"], true);
    assert_eq!(
        r[4]["chains"],
        json!([{"root":4096,"depth":1,"expression":"[1000]"}])
    );
    assert_eq!(r[6]["changed"], true);
    assert_eq!(r[6]["snapshot"], false);
    assert!(r[7]["error"].is_string());
    assert_eq!(r[8]["rows"][0]["address"], 12288);
    assert_eq!(r[9]["saved"], true);
}

#[test]
fn address_group_and_unresolved_reader_have_distinct_statuses() {
    let source = r#"<CheatTable><CheatEntries>
    <CheatEntry><ID>1</ID><GroupHeader>1</GroupHeader><Address>1000</Address>
    <CheatEntries><CheatEntry><ID>2</ID><VariableType>4 Bytes</VariableType><Address>+4</Address></CheatEntry></CheatEntries></CheatEntry>
    <CheatEntry><ID>3</ID><VariableType>4 Bytes</VariableType><Address>Absent</Address></CheatEntry>
    <CheatEntry><ID>4</ID><AssemblerScript>{$lua}
    error('This must never run')</AssemblerScript></CheatEntry>
    </CheatEntries></CheatTable>"#;
    let table = cheat_star::Table::parse(source.into()).unwrap();
    let m = cheat_star::scan::MemoryImage::parse(include_bytes!("fixtures/bytes.json")).unwrap();
    let result = table.compatibility_matrix(Some(&m)).unwrap();
    let rows = &result["entries"];
    assert_eq!(rows[0]["family"], "group");
    assert_eq!(rows[0]["resolution"], "passed");
    assert_eq!(rows[1]["resolution"], "passed");
    assert_eq!(rows[2]["resolution"], "blocked");
    assert_eq!(rows[3]["family"], "lua");
    assert_eq!(rows[3]["activation"], "not_tested");
}

#[test]
fn cli_launch_defaults_to_read_only_and_rejects_writes() {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.args([
        "--session",
        "--launch",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut session = Interactive::start(cmd);
    let status = session.call(json!({"op":"status"}));
    assert_eq!(status["context"], "linux");
    assert_eq!(status["writable"], false);
    let child_pid = status["pid"].as_u64().unwrap() as u32;

    let first = session.first_score();
    let addr = first["rows"][0]["address"].as_u64().unwrap();
    let added = session.call(json!({"op":"add","row":0,"name":"Score"}));
    assert_eq!(added["entry"], 0);

    let err_val = session.call(json!({"op":"write","address":addr,"kind":"I32","value":"999"}));
    assert_eq!(err_val["code"], "read_only");
    let err_hex = session.call(json!({"op":"write","address":addr,"hex":"E7 03 00 00"}));
    assert_eq!(err_hex["code"], "read_only");
    let err_entry = session.call(json!({"op":"write","entry":0,"value":"999"}));
    assert_eq!(err_entry["code"], "read_only");

    assert_eq!(session.call(json!({"op":"quit"})), json!({"quit":true}));
    session.finish();
    assert!(
        cheat_star::scan::Process::by_pid(child_pid).is_err(),
        "launched child {child_pid} must be reaped after quit"
    );
}

#[test]
fn cli_launch_allow_write_modifies_address_hex_and_entry_and_reaps_child() {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.args([
        "--session",
        "--launch",
        "--allow-write",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut session = Interactive::start(cmd);
    let status = session.call(json!({"op":"status"}));
    assert_eq!(status["context"], "linux");
    assert_eq!(status["writable"], true);
    let child_pid = status["pid"].as_u64().unwrap() as u32;

    let first = session.first_score();
    let addr = first["rows"][0]["address"].as_u64().unwrap();
    let added = session.call(json!({"op":"add","row":0,"name":"Score"}));
    assert_eq!(added["entry"], 0);

    let wrote = session.call(json!({"op":"write","address":addr,"kind":"I32","value":"123456"}));
    assert_eq!(
        wrote,
        json!({"context":"linux","address":addr,"bytes":4}),
        "{wrote}"
    );
    let next = session.call(json!({"op":"next","filter":"exact","value":"123456"}));
    assert_eq!(next["rows"][0]["address"], addr);
    assert_eq!(next["rows"][0]["value"], "123456");
    assert_eq!(
        session.call(json!({"op":"watch","entry":0})),
        json!({"context":"linux","address":addr,"value":"123456","editable":"123456"})
    );

    let wrote_hex = session.call(json!({"op":"write","address":addr,"hex":"2A 00 00 00"}));
    assert_eq!(
        wrote_hex,
        json!({"context":"linux","address":addr,"bytes":4})
    );
    assert_eq!(
        session.call(json!({"op":"watch","entry":0})),
        json!({"context":"linux","address":addr,"value":"42","editable":"42"})
    );

    for bad_hex in ["", "ABC", "GG"] {
        let err = session.call(json!({"op":"write","address":addr,"hex":bad_hex}));
        assert!(err["error"].is_string(), "{bad_hex}: {err}");
        assert_eq!(err["code"], "request", "{bad_hex}: {err}");
    }
    assert_eq!(
        session.call(json!({"op":"watch","entry":0})),
        json!({"context":"linux","address":addr,"value":"42","editable":"42"})
    );

    let wrote_entry = session.call(json!({"op":"write","entry":0,"value":"7777"}));
    assert_eq!(
        wrote_entry,
        json!({"context":"linux","address":addr,"bytes":4})
    );
    let next2 = session.call(json!({"op":"next","filter":"exact","value":"7777"}));
    assert_eq!(next2["rows"][0]["address"], addr);
    assert_eq!(
        session.call(json!({"op":"watch","entry":0})),
        json!({"context":"linux","address":addr,"value":"7777","editable":"7777"})
    );

    assert_eq!(session.call(json!({"op":"quit"})), json!({"quit":true}));
    session.finish();
    assert!(
        cheat_star::scan::Process::by_pid(child_pid).is_err(),
        "launched child {child_pid} must be reaped after quit"
    );
}

#[test]
fn cli_pid_allow_write_and_image_allow_write_rejection() {
    let mut command = Command::new("python3");
    command.args([
        "-c",
        r#"
import os, subprocess, sys
child = subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
assert child.stdout.readline()
os.set_inheritable(child.stdin.fileno(), True)
os.execv(sys.argv[2], [sys.argv[2], "--session", "--pid", str(child.pid), "--allow-write"])
"#,
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
        env!("CARGO_BIN_EXE_cheat-star"),
    ]);
    let mut session = Interactive::start(command);
    let status = session.call(json!({"op":"status"}));
    assert_eq!(status["context"], "linux");
    assert_eq!(status["writable"], true);
    let first = session.first_score();
    let addr = first["rows"][0]["address"].as_u64().unwrap();
    session.call(json!({"op":"add","row":0,"name":"Score"}));
    let wrote = session.call(json!({"op":"write","entry":0,"value":"5555"}));
    assert_eq!(wrote, json!({"context":"linux","address":addr,"bytes":4}));
    assert_eq!(
        session.call(json!({"op":"watch","entry":0})),
        json!({"context":"linux","address":addr,"value":"5555","editable":"5555"})
    );
    assert_eq!(session.call(json!({"op":"quit"})), json!({"quit":true}));
    session.finish();

    let rejected = Command::new(env!("CARGO_BIN_EXE_cheat-star"))
        .args([
            "--session",
            "--image",
            "tests/fixtures/bytes.json",
            "--allow-write",
        ])
        .output()
        .unwrap();
    assert_eq!(rejected.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("--allow-write"),
        "{}",
        String::from_utf8_lossy(&rejected.stderr)
    );

    let mut image_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    image_cmd.args(["--session", "--image", "tests/fixtures/bytes.json"]);
    let r = replay(
        image_cmd,
        vec![
            json!({"op":"status"}),
            json!({"op":"write","address":4100,"kind":"I32","value":"99"}),
            json!({"op":"quit"}),
        ],
    );
    assert_eq!(r[0]["writable"], false);
    assert!(r[1]["error"].is_string());
    assert_eq!(r[1]["code"], "request");
}

#[test]
fn cli_launch_argument_edges_and_teardown_on_disconnect_and_eof() {
    for bad_args in [
        &["--session", "--launch"][..],
        &[
            "--session",
            "--launch",
            env!("CARGO_BIN_EXE_cheat-star-fixture"),
        ][..],
        &["--session", "--launch", "--"][..],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_cheat-star"))
            .args(bad_args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{bad_args:?}");
    }

    // Flags after `--` are passed verbatim to the child and do not enable writes.
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.args([
        "--session",
        "--launch",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
        "--allow-write",
        "--flag",
    ]);
    let mut session = Interactive::start(cmd);
    let status = session.call(json!({"op":"status"}));
    assert_eq!(status["context"], "linux");
    assert_eq!(status["writable"], false);
    let child_pid = status["pid"].as_u64().unwrap() as u32;
    let cmdline = std::fs::read(format!("/proc/{child_pid}/cmdline")).unwrap();
    let argv: Vec<_> = cmdline
        .split(|&b| b == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect();
    assert_eq!(
        argv,
        vec![
            env!("CARGO_BIN_EXE_cheat-star-fixture"),
            "--allow-write",
            "--flag"
        ]
    );
    // Reaped immediately on disconnect while session stays alive.
    assert_eq!(
        session.call(json!({"op":"disconnect"})),
        json!({"context":"disconnected"})
    );
    assert!(
        cheat_star::scan::Process::by_pid(child_pid).is_err(),
        "launched child {child_pid} must be reaped after disconnect"
    );
    assert_eq!(session.call(json!({"op":"quit"})), json!({"quit":true}));
    session.finish();

    // Reaped cleanly on stdin EOF without explicit quit.
    let mut eof_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    eof_cmd.args([
        "--session",
        "--launch",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut eof_session = Interactive::start(eof_cmd);
    let eof_status = eof_session.call(json!({"op":"status"}));
    let eof_pid = eof_status["pid"].as_u64().unwrap() as u32;
    eof_session.finish();
    assert!(
        cheat_star::scan::Process::by_pid(eof_pid).is_err(),
        "launched child {eof_pid} must be reaped on stdin EOF"
    );
}

#[test]
fn cli_freeze_requires_writable_session_and_freezes_and_unfreezes_entries() {
    // 1. Read-only --launch rejects freeze with code "read_only".
    let mut ro_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    ro_cmd.args([
        "--session",
        "--launch",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut ro = Interactive::start(ro_cmd);
    let ro_status = ro.call(json!({"op":"status"}));
    assert_eq!(ro_status["writable"], false);
    assert_eq!(ro_status["frozen"], 0);
    ro.first_score();
    assert_eq!(
        ro.call(json!({"op":"add","row":0,"name":"Score"}))["entry"],
        0
    );
    let err = ro.call(json!({"op":"freeze","entry":0,"value":"777"}));
    assert_eq!(err["code"], "read_only", "{err}");
    assert_eq!(ro.call(json!({"op":"quit"})), json!({"quit":true}));
    ro.finish();

    // 2. Offline --image rejects freeze clearly.
    let mut img_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    img_cmd.args(["--session", "--image", "tests/fixtures/bytes.json"]);
    let img_replies = replay(
        img_cmd,
        vec![
            json!({"op":"first","kind":"I32","value":"40"}),
            json!({"op":"add","row":0,"name":"Score"}),
            json!({"op":"freeze","entry":0,"value":"99"}),
            json!({"op":"status"}),
            json!({"op":"quit"}),
        ],
    );
    assert_eq!(img_replies[2]["code"], "request");
    assert_eq!(img_replies[3]["frozen"], 0);

    // 3. Writable --launch --allow-write freezes, updates status, unfreezes, and cleans up.
    let mut rw_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    rw_cmd.args([
        "--session",
        "--launch",
        "--allow-write",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut rw = Interactive::start(rw_cmd);
    let st0 = rw.call(json!({"op":"status"}));
    assert_eq!(st0["writable"], true);
    assert_eq!(st0["frozen"], 0);
    let child_pid = st0["pid"].as_u64().unwrap() as u32;

    let first = rw.first_score();
    let addr = first["rows"][0]["address"].as_u64().unwrap();
    assert_eq!(
        rw.call(json!({"op":"add","row":0,"name":"Score"}))["entry"],
        0
    );

    // Invalid entry index and invalid value fail cleanly without creating frozen items.
    let bad_entry = rw.call(json!({"op":"freeze","entry":99,"value":"777"}));
    assert_eq!(bad_entry["code"], "request", "{bad_entry}");
    assert_eq!(rw.call(json!({"op":"status"}))["frozen"], 0);
    let bad_value = rw.call(json!({"op":"freeze","entry":0,"value":"not-a-number"}));
    assert_eq!(bad_value["code"], "request", "{bad_value}");
    assert_eq!(rw.call(json!({"op":"status"}))["frozen"], 0);

    let frz = rw.call(json!({"op":"freeze","entry":0,"value":"777"}));
    assert_eq!(frz, json!({"entry":0,"frozen":1,"value":"777"}));
    assert_eq!(rw.call(json!({"op":"status"}))["frozen"], 1);
    assert_eq!(
        rw.call(json!({"op":"watch","entry":0})),
        json!({"context":"linux","address":addr,"value":"777","editable":"777"})
    );

    let unfrz_one = rw.call(json!({"op":"unfreeze","entry":0}));
    assert_eq!(unfrz_one, json!({"frozen":0}));
    assert_eq!(rw.call(json!({"op":"status"}))["frozen"], 0);

    let frz2 = rw.call(json!({"op":"freeze","entry":0,"value":"888"}));
    assert_eq!(frz2, json!({"entry":0,"frozen":1,"value":"888"}));
    let unfrz_all = rw.call(json!({"op":"unfreeze"}));
    assert_eq!(unfrz_all, json!({"frozen":0}));
    assert_eq!(
        rw.call(json!({"op":"watch","entry":0})),
        json!({"context":"linux","address":addr,"value":"888","editable":"888"})
    );

    // Disconnect while frozen clears freezer, resets status.frozen to 0, and reaps child.
    assert_eq!(
        rw.call(json!({"op":"freeze","entry":0,"value":"999"}))["frozen"],
        1
    );
    assert_eq!(
        rw.call(json!({"op":"disconnect"})),
        json!({"context":"disconnected"})
    );
    assert_eq!(rw.call(json!({"op":"status"}))["frozen"], 0);
    assert!(
        cheat_star::scan::Process::by_pid(child_pid).is_err(),
        "launched child {child_pid} must be reaped after disconnect"
    );
    assert_eq!(rw.call(json!({"op":"quit"})), json!({"quit":true}));
    rw.finish();

    // Quit while frozen also stops freezer and reaps child cleanly.
    let mut quit_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    quit_cmd.args([
        "--session",
        "--launch",
        "--allow-write",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut q = Interactive::start(quit_cmd);
    let q_pid = q.call(json!({"op":"status"}))["pid"].as_u64().unwrap() as u32;
    q.first_score();
    q.call(json!({"op":"add","row":0,"name":"Score"}));
    assert_eq!(
        q.call(json!({"op":"freeze","entry":0,"value":"999"}))["frozen"],
        1
    );
    assert_eq!(q.call(json!({"op":"quit"})), json!({"quit":true}));
    q.finish();
    assert!(
        cheat_star::scan::Process::by_pid(q_pid).is_err(),
        "launched child {q_pid} must be reaped after quit"
    );
}

#[test]
fn cli_launch_reconnect_to_same_pid_preserves_launched_child() {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.args([
        "--session",
        "--launch",
        "--allow-write",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut session = Interactive::start(cmd);
    let st0 = session.call(json!({"op":"status"}));
    assert_eq!(st0["context"], "linux");
    assert_eq!(st0["writable"], true);
    let child_pid = st0["pid"].as_u64().unwrap() as u32;

    // Reconnecting to the same launched child PID must NOT kill it.
    let reconnected = session.call(json!({"op":"connect","pid":child_pid}));
    assert_eq!(reconnected["context"], "linux", "{reconnected}");
    assert_eq!(reconnected["pid"], child_pid, "{reconnected}");
    assert_eq!(reconnected["writable"], true, "{reconnected}");

    // Follow-up status and scan confirm the child is still alive and responsive.
    let st1 = session.call(json!({"op":"status"}));
    assert_eq!(st1["context"], "linux", "{st1}");
    assert_eq!(st1["pid"], child_pid, "{st1}");
    let first = session.first_score();
    assert!(first["count"].as_u64().unwrap() >= 1, "{first}");

    // Ownership is preserved so quit still cleanly reaps the child.
    assert_eq!(session.call(json!({"op":"quit"})), json!({"quit":true}));
    session.finish();
    assert!(
        cheat_star::scan::Process::by_pid(child_pid).is_err(),
        "launched child {child_pid} must be reaped after quit"
    );
}

#[test]
fn cli_status_exposes_freeze_fatal_and_per_entry_freeze_errors() {
    let dir = tempfile::tempdir().unwrap();
    let ct_path = dir.path().join("ptr.CT");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.args([
        "--session",
        "--launch",
        "--allow-write",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut session = Interactive::start(cmd);

    // Baseline status includes freeze_fatal: null and freeze_errors: {}.
    let st0 = session.call(json!({"op":"status"}));
    assert_eq!(st0["freeze_fatal"], Value::Null, "{st0}");
    assert_eq!(st0["freeze_errors"], json!({}), "{st0}");

    // Locate score (I32 = 713942875) and u64 (18000000000000000003) in the live fixture.
    let score_scan = session.first_score();
    let score_addr = score_scan["rows"][0]["address"].as_u64().unwrap();
    let ptr_deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let ptr_addr = loop {
        let ptr_scan =
            session.call(json!({"op":"first","kind":"U64","value":"18000000000000000003"}));
        if let Some(addr) = ptr_scan["rows"][0]["address"].as_u64() {
            break addr;
        }
        assert!(
            std::time::Instant::now() < ptr_deadline,
            "fixture heap sample did not initialize in time: {ptr_scan}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };

    // Point u64 at score_addr and open a CT with entry 0 = [ptr_addr] (4 Bytes).
    let w = session.call(json!({
        "op": "write",
        "address": ptr_addr,
        "kind": "U64",
        "value": score_addr.to_string(),
    }));
    assert_eq!(w["bytes"], 8, "{w}");
    std::fs::write(
        &ct_path,
        format!(
            "<CheatTable><CheatEntries><CheatEntry><ID>1</ID><VariableType>4 Bytes</VariableType><Address>[{ptr_addr:X}]</Address></CheatEntry></CheatEntries></CheatTable>"
        ),
    )
    .unwrap();
    assert_eq!(
        session.call(json!({"op":"open","path":ct_path}))["entries"],
        1
    );

    // Freeze entry 0 at 777; initially no freeze errors.
    assert_eq!(
        session.call(json!({"op":"freeze","entry":0,"value":"777"}))["frozen"],
        1
    );
    let st1 = session.call(json!({"op":"status"}));
    assert_eq!(st1["frozen"], 1);
    assert_eq!(st1["freeze_fatal"], Value::Null);
    assert_eq!(st1["freeze_errors"], json!({}));

    // Zero the pointer so the freezer hits a per-entry Null pointer error.
    let z = session.call(json!({
        "op": "write",
        "address": ptr_addr,
        "kind": "U64",
        "value": "0",
    }));
    assert_eq!(z["bytes"], 8, "{z}");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        let st = session.call(json!({"op":"status"}));
        if let Some(msg) = st["freeze_errors"]["0"].as_str() {
            assert!(msg.contains("Null pointer"), "{st}");
            assert_eq!(st["freeze_fatal"], Value::Null, "{st}");
            assert_eq!(st["frozen"], 1, "{st}");
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "expected freeze_errors[0] in status: {st}"
        );
        std::thread::sleep(std::time::Duration::from_millis(15));
    }

    // Restoring the pointer clears freeze_errors on the next freeze tick.
    session.call(json!({
        "op": "write",
        "address": ptr_addr,
        "kind": "U64",
        "value": score_addr.to_string(),
    }));
    let clear_deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        let st = session.call(json!({"op":"status"}));
        if st["freeze_errors"] == json!({}) {
            break;
        }
        assert!(
            std::time::Instant::now() < clear_deadline,
            "expected freeze_errors to clear: {st}"
        );
        std::thread::sleep(std::time::Duration::from_millis(15));
    }

    assert_eq!(session.call(json!({"op":"quit"})), json!({"quit":true}));
    session.finish();
}

#[test]
fn cli_launch_connect_away_stops_and_reaps_launched_child() {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.args([
        "--session",
        "--launch",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut session = Interactive::start(cmd);
    let st0 = session.call(json!({"op":"status"}));
    assert_eq!(st0["context"], "linux");
    let child_pid = st0["pid"].as_u64().unwrap() as u32;

    let switched = session.call(json!({"op":"connect","image":"tests/fixtures/bytes.json"}));
    assert_eq!(switched["context"], "image", "{switched}");
    assert!(
        cheat_star::scan::Process::by_pid(child_pid).is_err(),
        "launched child {child_pid} must be reaped when connecting to another target"
    );

    assert_eq!(session.call(json!({"op":"quit"})), json!({"quit":true}));
    session.finish();
}

#[test]
fn cli_watch_exposes_editable_for_whole_fixed_point_and_nul_padded_strings() {
    let dir = tempfile::tempdir().unwrap();
    let image_path = dir.path().join("editable.json");
    let ct_path = dir.path().join("editable.CT");

    // 0x1000: 1_234_567_i64 (12.34567 at x100000 scale) = 87 D6 12 00 00 00 00 00
    // 0x1010: UTF-8 "Hi" zero-padded to 8 bytes
    // 0x1020: UTF-16LE "Hi" zero-padded to 4 code units (8 bytes)
    std::fs::write(
        &image_path,
        json!({
            "pointer_size": 8,
            "segments": [
                {"address": "1000", "bytes": "87 D6 12 00 00 00 00 00"},
                {"address": "1010", "bytes": "48 69 00 00 00 00 00 00"},
                {"address": "1020", "bytes": "48 00 69 00 00 00 00 00"}
            ]
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        &ct_path,
        r#"<CheatTable><CheatEntries>
            <CheatEntry>
                <ID>1</ID>
                <VariableType>Custom</VariableType>
                <CustomType>CK3 Whole Number</CustomType>
                <Address>1000</Address>
            </CheatEntry>
            <CheatEntry>
                <ID>2</ID>
                <VariableType>String</VariableType>
                <Length>8</Length>
                <Unicode>0</Unicode>
                <Address>1010</Address>
            </CheatEntry>
            <CheatEntry>
                <ID>3</ID>
                <VariableType>String</VariableType>
                <Length>4</Length>
                <Unicode>1</Unicode>
                <Address>1020</Address>
            </CheatEntry>
        </CheatEntries></CheatTable>"#,
    )
    .unwrap();

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.args(["--session", "--image"]).arg(&image_path);
    let r = replay(
        cmd,
        vec![
            json!({"op":"open","path":ct_path}),
            json!({"op":"watch","entry":0}),
            json!({"op":"watch","entry":1}),
            json!({"op":"watch","entry":2}),
            json!({"op":"quit"}),
        ],
    );
    assert_eq!(r[0]["entries"], 3);
    assert_eq!(
        r[1],
        json!({"context":"image","address":0x1000,"value":"12","editable":"12.34567"})
    );
    assert_eq!(
        r[2],
        json!({"context":"image","address":0x1010,"value":"Hi\0\0\0\0\0\0","editable":"Hi"})
    );
    assert_eq!(
        r[3],
        json!({"context":"image","address":0x1020,"value":"Hi\0\0","editable":"Hi"})
    );
    assert_eq!(r[4], json!({"quit":true}));
}

#[test]
fn cli_modules_and_aob_module_work_on_linux_and_image_sessions() {
    // 1. Live Linux session via --launch.
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.args([
        "--session",
        "--launch",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut session = Interactive::start(cmd);

    let mods = session.call(json!({"op":"modules"}));
    assert_eq!(mods["context"], "linux", "{mods}");
    let list = mods["modules"].as_array().unwrap();
    let fixture = list
        .iter()
        .find(|m| m["name"] == "cheat-star-fixture")
        .expect("cheat-star-fixture missing from modules reply");
    assert_eq!(fixture["format"], "elf");
    assert_eq!(fixture["pointer_width"], size_of::<usize>());
    assert!(fixture["size"].as_u64().unwrap() >= 0x1000);

    let aob = session.call(json!({
        "op": "aob_module",
        "module": "cheat-star-fixture",
        "pattern": "DE AD 42 19 ?? C3 55 A8 11 9F 6B 04 E2 3C 8D 77"
    }));
    assert_eq!(aob["context"], "linux", "{aob}");
    assert!(aob["count"].as_u64().unwrap() >= 1, "{aob}");
    assert!(!aob["matches"].as_array().unwrap().is_empty());

    let missing = session.call(json!({
        "op": "aob_module",
        "module": "does-not-exist.so",
        "pattern": "90 90"
    }));
    assert_eq!(missing["code"], "request", "{missing}");

    assert_eq!(session.call(json!({"op":"quit"})), json!({"quit":true}));
    session.finish();

    // 2. Offline image session.
    let mut img_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    img_cmd.args(["--session", "--image", "tests/fixtures/bytes.json"]);
    let r = replay(
        img_cmd,
        vec![
            json!({"op":"modules"}),
            json!({"op":"aob_module","module":"Demo.bin","pattern":"A? 71 ?? C4"}),
            json!({"op":"quit"}),
        ],
    );
    assert_eq!(r[0]["context"], "image");
    assert_eq!(r[0]["modules"][0]["name"], "Demo.bin");
    assert_eq!(r[0]["modules"][0]["base"], 0x1000);
    assert_eq!(r[0]["modules"][0]["size"], 8);
    assert_eq!(r[0]["modules"][0]["format"], "mapped");
    assert_eq!(r[1]["count"], 1);
    assert_eq!(r[1]["matches"][0]["address"], 0x1000);
    assert_eq!(r[2], json!({"quit":true}));
}

#[test]
fn cli_run_lua_live_launch_writes_and_reaps_child_and_rejects_bad_flags() {
    let dir = tempfile::tempdir().unwrap();
    let rw_ct = dir.path().join("live_rw.CT");
    std::fs::write(
        &rw_ct,
        r#"<CheatTable><LuaScript><![CDATA[
local pid = getOpenedProcessID()
assert(pid > 0)
local marker = AOBScanModuleUnique('cheat-star-fixture', 'DE AD 42 19 7E C3 55 A8 11 9F 6B 04 E2 3C 8D 77')
assert(marker and marker > 0)
local ms = createMemScan()
local fl = createFoundList(ms)
ms.firstScan(soExactValue, vtDword, rtRounded, '713942875', nil, 0, -1, '+W', fsmAligned, '4')
fl.initialize()
assert(fl.Count >= 1)
local score = tonumber(fl[0], 16)
assert(writeInteger(score, 54321))
assert(readInteger(score) == 54321)
fl.destroy()
ms.destroy()
print(pid)
print(readInteger(score))
]]></LuaScript></CheatTable>"#,
    )
    .unwrap();

    // 1. --run-lua --launch --allow-write mutates live memory and reaps child.
    let out = Command::new(env!("CARGO_BIN_EXE_cheat-star"))
        .args([
            "--run-lua",
            rw_ct.to_str().unwrap(),
            "--launch",
            "--allow-write",
            "--",
            env!("CARGO_BIN_EXE_cheat-star-fixture"),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let child_pid: u32 = report["output"][0].as_str().unwrap().parse().unwrap();
    assert_eq!(report["output"][1], "54321");
    assert_eq!(report["writes"]["operations"], 1);
    assert_eq!(report["writes"]["bytes"], 4);
    assert!(
        cheat_star::scan::Process::by_pid(child_pid).is_err(),
        "launched child {child_pid} must be reaped after --run-lua"
    );

    // 2. --run-lua --launch (read-only) fails when script tries to write and still reaps child.
    let ro_out = Command::new(env!("CARGO_BIN_EXE_cheat-star"))
        .args([
            "--run-lua",
            rw_ct.to_str().unwrap(),
            "--launch",
            "--",
            env!("CARGO_BIN_EXE_cheat-star-fixture"),
        ])
        .output()
        .unwrap();
    assert!(!ro_out.status.success());

    // 3. Reject conflicting --run-lua flag combinations with exit status 2.
    let ct_s = rw_ct.to_str().unwrap();
    let fixture = env!("CARGO_BIN_EXE_cheat-star-fixture");
    for bad in [
        &[
            "--run-lua",
            ct_s,
            "--memory",
            "tests/fixtures/bytes.json",
            "--pid",
            "1",
        ][..],
        &[
            "--run-lua",
            ct_s,
            "--memory",
            "tests/fixtures/bytes.json",
            "--allow-write",
        ][..],
        &["--run-lua", ct_s, "--allow-write"][..],
        &[
            "--run-lua",
            ct_s,
            "--launch",
            "--simulate-writes",
            "--",
            fixture,
        ][..],
        &["--run-lua", ct_s, "--launch"][..],
    ] {
        let res = Command::new(env!("CARGO_BIN_EXE_cheat-star"))
            .args(bad)
            .output()
            .unwrap();
        assert_eq!(res.status.code(), Some(2), "{bad:?}");
    }

    // 4. Invalid CHEAT_STAR_LUA_TIMEOUT exits with status 2 before launching any child.
    for bad_timeout in ["0", "abc", "3601"] {
        let res = Command::new(env!("CARGO_BIN_EXE_cheat-star"))
            .env("CHEAT_STAR_LUA_TIMEOUT", bad_timeout)
            .args(["--run-lua", ct_s, "--launch", "--", fixture])
            .output()
            .unwrap();
        assert_eq!(res.status.code(), Some(2), "timeout={bad_timeout}");
        assert!(
            String::from_utf8_lossy(&res.stderr).contains("CHEAT_STAR_LUA_TIMEOUT"),
            "{}",
            String::from_utf8_lossy(&res.stderr)
        );
    }
}

#[test]
fn cli_session_run_lua_mutates_watched_entry_and_reaps_child() {
    let dir = tempfile::tempdir().unwrap();
    let ct_path = dir.path().join("session_lua.CT");

    // Start writable session against cheat-star-fixture.
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.args([
        "--session",
        "--launch",
        "--allow-write",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut session = Interactive::start(cmd);
    let st = session.call(json!({"op":"status"}));
    assert_eq!(st["writable"], true);
    let child_pid = st["pid"].as_u64().unwrap() as u32;

    let first = session.first_score();
    let score_addr = first["rows"][0]["address"].as_u64().unwrap();

    std::fs::write(
        &ct_path,
        format!(
            r#"<CheatTable>
            <CheatEntries>
              <CheatEntry>
                <ID>1</ID>
                <Description>"Score"</Description>
                <VariableType>4 Bytes</VariableType>
                <Address>{score_addr:X}</Address>
              </CheatEntry>
              <CheatEntry>
                <ID>10</ID>
                <Description>"SetScore"</Description>
                <VariableType>Auto Assembler Script</VariableType>
                <AssemblerScript>[ENABLE]
{{$lua}}
local rec = getAddressList().getMemoryRecordByDescription('Score')
assert(rec.NumericalValue == 713942875)
rec.Value = '987654'
print('updated', rec.Value)
{{$asm}}
[DISABLE]
</AssemblerScript>
              </CheatEntry>
            </CheatEntries>
            <LuaScript><![CDATA[
assert(getOpenedProcessID() == {child_pid})
print('init-ok')
]]></LuaScript>
            </CheatTable>"#
        ),
    )
    .unwrap();

    assert_eq!(
        session.call(json!({"op":"open","path":ct_path}))["entries"],
        2
    );
    let run = session.call(json!({"op":"run_lua","record":"10"}));
    assert_eq!(
        run["output"],
        json!(["init-ok", "updated\t987654"]),
        "{run}"
    );
    assert_eq!(run["writes"]["operations"], 1);
    assert_eq!(run["writes"]["bytes"], 4);

    // Watch confirms the live child process holds the Lua-written value.
    assert_eq!(
        session.call(json!({"op":"watch","entry":0})),
        json!({"context":"linux","address":score_addr,"value":"987654","editable":"987654"})
    );

    assert_eq!(session.call(json!({"op":"quit"})), json!({"quit":true}));
    session.finish();
    assert!(
        cheat_star::scan::Process::by_pid(child_pid).is_err(),
        "launched child {child_pid} must be reaped after session quit"
    );

    // Read-only live --session --launch supports read-only run_lua, rejects writes cleanly,
    // preserves session state/transactional invariants, and reaps child on quit.
    let mut ro_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    ro_cmd.args([
        "--session",
        "--launch",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut ro = Interactive::start(ro_cmd);
    let ro_st = ro.call(json!({"op":"status"}));
    assert_eq!(ro_st["context"], "linux");
    assert_eq!(ro_st["writable"], false);
    let ro_pid = ro_st["pid"].as_u64().unwrap() as u32;
    let ro_first = ro.first_score();
    let ro_score = ro_first["rows"][0]["address"].as_u64().unwrap();
    let ro_ct = dir.path().join("session_ro_lua.CT");
    std::fs::write(
        &ro_ct,
        format!(
            r#"<CheatTable>
            <CheatEntries>
              <CheatEntry>
                <ID>1</ID>
                <Description>"Score"</Description>
                <VariableType>4 Bytes</VariableType>
                <Address>{ro_score:X}</Address>
              </CheatEntry>
              <CheatEntry>
                <ID>20</ID>
                <Description>"TryWrite"</Description>
                <VariableType>Auto Assembler Script</VariableType>
                <AssemblerScript>[ENABLE]
{{$lua}}
getAddressList().getMemoryRecordByDescription('Score').Value = '111'
{{$asm}}
[DISABLE]
</AssemblerScript>
              </CheatEntry>
            </CheatEntries>
            <LuaScript><![CDATA[
assert(getOpenedProcessID() == {ro_pid})
assert(writeInteger == nil and writeBytes == nil)
print('ro-read', readInteger(0x{ro_score:X}))
]]></LuaScript>
            </CheatTable>"#
        ),
    )
    .unwrap();
    assert_eq!(ro.call(json!({"op":"open","path":ro_ct}))["entries"], 2);
    let ro_run = ro.call(json!({"op":"run_lua"}));
    assert_eq!(ro_run["output"], json!(["ro-read\t713942875"]), "{ro_run}");
    assert!(ro_run.get("writes").is_none(), "{ro_run}");

    let ro_err = ro.call(json!({"op":"run_lua","record":"20"}));
    assert!(ro_err["error"].is_string(), "{ro_err}");
    // Session remains healthy and live memory is untouched.
    assert_eq!(ro.call(json!({"op":"status"}))["pid"], ro_pid);
    assert_eq!(
        ro.call(json!({"op":"watch","entry":0})),
        json!({"context":"linux","address":ro_score,"value":"713942875","editable":"713942875"})
    );
    assert_eq!(ro.call(json!({"op":"quit"})), json!({"quit":true}));
    ro.finish();
    assert!(
        cheat_star::scan::Process::by_pid(ro_pid).is_err(),
        "read-only launched child {ro_pid} must be reaped after session quit"
    );

    // Offline image session supports read-only run_lua too.
    let img_ct = dir.path().join("img_lua.CT");
    std::fs::write(
        &img_ct,
        r#"<CheatTable><LuaScript>print(readInteger(0x1004))</LuaScript></CheatTable>"#,
    )
    .unwrap();
    let mut img_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    img_cmd.args(["--session", "--image", "tests/fixtures/bytes.json"]);
    let replies = replay(
        img_cmd,
        vec![
            json!({"op":"open","path":img_ct}),
            json!({"op":"run_lua"}),
            json!({"op":"quit"}),
        ],
    );
    assert_eq!(replies[1]["output"], json!(["40"]), "{replies:?}");
}

#[test]
fn cli_session_run_lua_read_only_aa_write_returns_read_only_code_without_simulate_writes() {
    let dir = tempfile::tempdir().unwrap();
    let mut ro_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    ro_cmd.args([
        "--session",
        "--launch",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut ro = Interactive::start(ro_cmd);
    let st = ro.call(json!({"op":"status"}));
    assert_eq!(st["writable"], false);
    let pid = st["pid"].as_u64().unwrap() as u32;
    let first = ro.first_score();
    let score = first["rows"][0]["address"].as_u64().unwrap();

    let ct_path = dir.path().join("aa_ro.CT");
    std::fs::write(
        &ct_path,
        format!(
            r#"<CheatTable><CheatEntries>
              <CheatEntry>
                <ID>1</ID>
                <Description>"Score"</Description>
                <VariableType>4 Bytes</VariableType>
                <Address>{score:X}</Address>
              </CheatEntry>
              <CheatEntry>
                <ID>2</ID>
                <Description>"WriteAA"</Description>
                <VariableType>Auto Assembler Script</VariableType>
                <AssemblerScript>[ENABLE]
{score:X}:
dd #999
[DISABLE]
</AssemblerScript>
              </CheatEntry>
            </CheatEntries></CheatTable>"#
        ),
    )
    .unwrap();
    assert_eq!(ro.call(json!({"op":"open","path":ct_path}))["entries"], 2);
    let err = ro.call(json!({"op":"run_lua","record":"2"}));
    assert_eq!(err["code"], "read_only", "{err}");
    let msg = err["error"].as_str().unwrap();
    assert!(msg.contains("--allow-write"), "{msg}");
    assert!(!msg.contains("--simulate-writes"), "{msg}");

    // Session remains healthy and live memory is untouched.
    assert_eq!(ro.call(json!({"op":"status"}))["pid"], pid);
    assert_eq!(
        ro.call(json!({"op":"watch","entry":0}))["value"],
        "713942875"
    );
    assert_eq!(ro.call(json!({"op":"quit"})), json!({"quit":true}));
    ro.finish();
    assert!(cheat_star::scan::Process::by_pid(pid).is_err());
}

#[test]
fn cli_session_run_lua_respects_timeout_cooperatively_and_keeps_session_alive() {
    let dir = tempfile::tempdir().unwrap();
    let slow_ct = dir.path().join("slow_scan.CT");
    // Repeated non-anchored nibble AOB scans over a 32 MiB zero mapping spend
    // wall time inside native scanning with minimal Lua instruction count.
    std::fs::write(
        &slow_ct,
        r#"<CheatTable><LuaScript><![CDATA[
for i = 1, 200 do
  AOBScan('F? E? D? C? B? A? 9? 8?')
end
print('finished')
]]></LuaScript></CheatTable>"#,
    )
    .unwrap();

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.env("CHEAT_STAR_LUA_TIMEOUT", "1").args([
        "--session",
        "--launch",
        "--",
        "python3",
        "-I",
        "-S",
        "-c",
        r#"import mmap, sys; m = mmap.mmap(-1, 32 << 20); print("OK", flush=True); sys.stdin.readline()"#,
    ]);
    let mut session = Interactive::start(cmd);
    let st = session.call(json!({"op":"status"}));
    assert_eq!(st["context"], "linux");
    let pid = st["pid"].as_u64().unwrap() as u32;
    assert_eq!(
        session.call(json!({"op":"open","path":slow_ct}))["entries"],
        0
    );

    let start = std::time::Instant::now();
    let reply = session.call(json!({"op":"run_lua"}));
    let elapsed = start.elapsed();

    let msg = reply["error"].as_str().expect("expected timeout error");
    assert!(msg.contains("Lua wall time limit exceeded"), "{reply}");
    assert!(
        elapsed >= std::time::Duration::from_millis(900)
            && elapsed < std::time::Duration::from_millis(1300),
        "expected timeout near 1s, took {elapsed:?}"
    );

    // Subsequent status on the exact same session must still succeed.
    let after = session.call(json!({"op":"status"}));
    assert_eq!(after["context"], "linux", "{after}");
    assert_eq!(after["pid"], pid, "{after}");
    assert_eq!(session.call(json!({"op":"quit"})), json!({"quit":true}));
    session.finish();
    assert!(cheat_star::scan::Process::by_pid(pid).is_err());

    // Invalid CHEAT_STAR_LUA_TIMEOUT returns an error without killing the session.
    let mut bad_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    bad_cmd.env("CHEAT_STAR_LUA_TIMEOUT", "0").args([
        "--session",
        "--image",
        "tests/fixtures/bytes.json",
    ]);
    let replies = replay(
        bad_cmd,
        vec![
            json!({"op":"open","path":slow_ct}),
            json!({"op":"run_lua"}),
            json!({"op":"status"}),
            json!({"op":"quit"}),
        ],
    );
    assert!(
        replies[1]["error"]
            .as_str()
            .is_some_and(|e| e.contains("CHEAT_STAR_LUA_TIMEOUT")),
        "{replies:?}"
    );
    assert_eq!(replies[2]["context"], "image", "{replies:?}");
    assert_eq!(replies[3], json!({"quit":true}));
}

#[test]
fn cli_pointer_scan_reconnect_rescan_add_and_watch() {
    // Spawn two independent fixture children under the same exec'd cheat-star process
    // so both PIDs are direct children (satisfies Linux Yama ptrace_scope=1).
    let dir = tempfile::tempdir().unwrap();
    let meta = dir.path().join("children.json");
    let mut command = Command::new("python3");
    command.args([
        "-c",
        r#"
import json, os, subprocess, sys
c1 = subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
h1 = json.loads(c1.stdout.readline().decode())
c2 = subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
h2 = json.loads(c2.stdout.readline().decode())
with open(sys.argv[3], "w") as f:
    json.dump({"h1": h1, "h2": h2}, f)
os.set_inheritable(c1.stdin.fileno(), True)
os.set_inheritable(c2.stdin.fileno(), True)
os.execv(sys.argv[2], [sys.argv[2], "--session", "--pid", str(c1.pid)])
"#,
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
        env!("CARGO_BIN_EXE_cheat-star"),
        meta.to_str().unwrap(),
    ]);
    let mut session = Interactive::start(command);

    // Wait for python wrapper to write metadata and exec cheat-star.
    let st0 = session.call(json!({"op":"status"}));
    assert_eq!(st0["context"], "linux", "{st0}");
    assert_eq!(st0["pointers"], 0, "{st0}");

    let info: Value = serde_json::from_str(&std::fs::read_to_string(&meta).unwrap()).unwrap();
    let target1 = u64::from_str_radix(
        info["h1"]["fields"]["chain_target"]
            .as_str()
            .unwrap()
            .strip_prefix("0x")
            .unwrap(),
        16,
    )
    .unwrap();
    let pid2 = info["h2"]["pid"].as_u64().unwrap() as u32;
    let target2 = u64::from_str_radix(
        info["h2"]["fields"]["chain_target"]
            .as_str()
            .unwrap()
            .strip_prefix("0x")
            .unwrap(),
        16,
    )
    .unwrap();

    // 1. Scan pointers in child #1.
    let scan = session.call(json!({
        "op": "pointer_scan",
        "target": target1,
        "max_depth": 3,
        "max_offset": 256,
        "static_only": true,
    }));
    let count1 = scan["count"].as_u64().unwrap();
    assert!(count1 >= 1, "{scan}");
    assert_eq!(session.call(json!({"op":"status"}))["pointers"], count1);

    // 2. Reconnect to fresh child #2; pointers MUST be preserved across connect!
    let conn = session.call(json!({"op":"connect","pid":pid2}));
    assert_eq!(conn["context"], "linux", "{conn}");
    assert_eq!(conn["pid"], pid2, "{conn}");
    assert_eq!(conn["pointers"], count1, "{conn}");

    // 3. Rescan against child #2's ASLR-shifted target.
    let rescan = session.call(json!({"op":"pointer_rescan","target":target2}));
    let paths2 = rescan["paths"].as_array().unwrap();
    assert!(!paths2.is_empty(), "{rescan}");
    let idx = paths2
        .iter()
        .position(|p| p["module"] == "cheat-star-fixture" && p["offsets"] == json!([0x20, 0x18]))
        .unwrap_or_else(|| panic!("missing static chain after rescan: {rescan}"));

    // 4. Add surviving pointer path to table and watch it live!
    let added = session.call(json!({
        "op": "pointer_add",
        "index": idx,
        "name": "ChainTarget",
        "kind": "I32",
    }));
    assert_eq!(added["entry"], 0, "{added}");

    let watched = session.call(json!({"op":"watch","entry":0}));
    assert_eq!(watched["context"], "linux", "{watched}");
    assert_eq!(watched["address"], target2, "{watched}");
    assert_eq!(watched["value"], "555", "{watched}");

    // 5. Explicit disconnect clears pointers.
    assert_eq!(
        session.call(json!({"op":"disconnect"})),
        json!({"context":"disconnected"})
    );
    assert_eq!(session.call(json!({"op":"status"}))["pointers"], 0);
    assert_eq!(session.call(json!({"op":"quit"})), json!({"quit":true}));
    session.finish();
}

#[test]
fn cli_image_pointer_scan_rescan_and_add_work_offline() {
    let dir = tempfile::tempdir().unwrap();
    let img1 = dir.path().join("img1.json");
    let img2 = dir.path().join("img2.json");
    std::fs::write(
        &img1,
        json!({
            "pointer_size": 4,
            "modules": [{"name": "demo.exe", "base": "1000", "size": "1000"}],
            "segments": [
                {"address": "1010", "bytes": "00 20 00 00"},
                {"address": "2000", "bytes": "00 00 00 00 00 00 00 00 2B 02 00 00"},
            ]
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        &img2,
        json!({
            "pointer_size": 4,
            "modules": [{"name": "demo.exe", "base": "5000", "size": "1000"}],
            "segments": [
                {"address": "5010", "bytes": "00 60 00 00"},
                {"address": "6000", "bytes": "00 00 00 00 00 00 00 00 7B 03 00 00"},
            ]
        })
        .to_string(),
    )
    .unwrap();

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.args(["--session", "--image"]).arg(&img1);
    let r = replay(
        cmd,
        vec![
            json!({"op":"pointer_rescan","target":0x2008}),
            json!({"op":"pointer_scan","target":0x2008,"max_depth":2,"max_offset":64,"static_only":true}),
            json!({"op":"connect","image":img2}),
            json!({"op":"pointer_rescan","target":0x6008}),
            json!({"op":"pointer_add","index":0,"name":"OfflinePtr","kind":"I32"}),
            json!({"op":"watch","entry":0}),
            json!({"op":"quit"}),
        ],
    );
    assert!(r[0]["error"].is_string(), "{r:?}");
    assert_eq!(r[1]["count"], 1, "{r:?}");
    assert_eq!(r[1]["paths"][0]["expression"], r#"["demo.exe"+10]+8"#);
    assert_eq!(r[2]["pointers"], 1, "{r:?}");
    assert_eq!(r[3]["count"], 1, "{r:?}");
    assert_eq!(r[3]["paths"][0]["root"], 0x5010);
    assert_eq!(r[4]["entry"], 0);
    assert_eq!(r[5]["address"], 0x6008);
    assert_eq!(r[5]["value"], "891");
    assert_eq!(r[6], json!({"quit":true}));
}

#[test]
fn cli_pointer_warnings_survive_reconnect_and_rescan_until_a_new_scan_or_disconnect() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("packed.json");
    std::fs::write(
        &image,
        json!({
            "pointer_size": 8,
            "modules": [{"name": "demo.exe", "base": "1000", "size": "100"}],
            "segments": [
                {"address": "1001", "bytes": "0020000000000000".repeat(4)},
                {"address": "2000", "bytes": "7B000000"}
            ]
        })
        .to_string(),
    )
    .unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.args(["--session", "--image"]).arg(&image);
    let limited = json!({"op":"pointer_scan","target":0x2000,"unaligned":true,
        "max_edges":3,"max_results":1,"max_visits":2});
    let replies = replay(
        cmd,
        vec![
            limited.clone(),
            json!({"op":"connect","image":image}),
            json!({"op":"pointer_rescan","target":0x2000}),
            json!({"op":"status"}),
            json!({"op":"pointer_scan","target":0x2000,"unaligned":true}),
            limited,
            json!({"op":"disconnect"}),
            json!({"op":"status"}),
            json!({"op":"quit"}),
        ],
    );
    for i in [0, 1, 2, 3, 4, 5, 7] {
        for key in ["truncated_edges", "truncated_results", "truncated_search"] {
            assert_eq!(
                replies[i][key],
                !matches!(i, 4 | 7),
                "{i} {key} {:?}",
                replies[i]
            );
        }
    }
    assert_eq!(replies[2]["count"], 1);
    assert_eq!(replies[4]["count"], 4);
    assert_eq!(replies[7]["pointers"], 0);
}

#[test]
fn cli_disassemble_works_on_image_and_live_launched_child() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("code.json");
    std::fs::write(
        &image,
        json!({
            "pointer_size": 8,
            "modules": [{"name": "demo.exe", "base": "1000", "size": "1000"}],
            "segments": [{
                "address": "1000",
                "bytes": "48 89 E5 E8 10 00 00 00 C3 06 90",
                "protection": "X"
            }]
        })
        .to_string(),
    )
    .unwrap();
    let mut img_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    img_cmd.args(["--session", "--image"]).arg(&image);
    let replies = replay(
        img_cmd,
        vec![
            json!({"op":"disassemble","address":0x1000,"count":8}),
            json!({"op":"disassemble","address":0x1000,"count":0}),
            json!({"op":"disassemble","address":0x9000}),
            json!({"op":"quit"}),
        ],
    );
    assert_eq!(replies[0]["context"], "image", "{replies:?}");
    assert_eq!(replies[0]["bitness"], 64);
    let insns = replies[0]["instructions"].as_array().unwrap();
    assert_eq!(insns.len(), 5);
    assert_eq!(insns[0]["valid"], true);
    assert_eq!(insns[3]["valid"], false);
    assert_eq!(insns[3]["hex"], "06");
    assert_eq!(insns[4]["text"], "nop");
    assert_eq!(insns[0]["text"], "mov rbp,rsp");
    assert_eq!(insns[0]["hex"], "48 89 E5");
    assert_eq!(insns[1]["branch_target"], 0x1018);
    assert_eq!(insns[1]["symbol"], "demo.exe+18");
    assert_eq!(insns[2]["text"], "ret");
    assert!(replies[1]["error"].is_string());
    assert_eq!(replies[2]["code"], "missing");

    // Live launched child disassembly via JSONL.
    let mut live_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    live_cmd.args([
        "--session",
        "--launch",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut session = Interactive::start(live_cmd);
    let aob = session.call(json!({
        "op": "aob_module",
        "module": "cheat-star-fixture",
        "pattern": "C3",
        "protection": "+X"
    }));
    let code_addr = aob["matches"][0]["address"]
        .as_u64()
        .expect("expected executable ret byte in fixture");
    let dis = session.call(json!({"op":"disassemble","address":code_addr,"count":4}));
    assert_eq!(dis["context"], "linux", "{dis}");
    assert_eq!(dis["bitness"], u64::from(usize::BITS));
    let live_insns = dis["instructions"].as_array().unwrap();
    assert!(!live_insns.is_empty());
    assert_eq!(live_insns[0]["address"], code_addr);
    assert_eq!(live_insns[0]["text"], "ret");
    assert_eq!(session.call(json!({"op":"quit"})), json!({"quit":true}));
    session.finish();
}

#[test]
fn cli_assemble_and_auto_assemble_work_on_image_and_live_process() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("aa.json");
    std::fs::write(
        &image,
        json!({
            "pointer_size": 8,
            "modules": [{"name": "demo.exe", "base": "1000", "size": "1000"}],
            "segments": [{
                "address": "1000",
                "bytes": "55 48 89 E5 90 90 90 90 C3",
                "protection": "XW"
            }]
        })
        .to_string(),
    )
    .unwrap();

    // 1. Offline image: assemble + auto_assemble_check succeed; auto_assemble rejected read-only.
    let mut img_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    img_cmd.args(["--session", "--image"]).arg(&image);
    let replies = replay(
        img_cmd,
        vec![
            json!({"op":"assemble","address":0x1000,"instruction":"mov eax, #999"}),
            json!({"op":"auto_assemble_check","script":"assert(1000, 55 48 89 E5)\n1000:\n  mov eax, #999\n  ret","enable":true}),
            json!({"op":"auto_assemble","script":"1000:\n  nop"}),
            json!({"op":"quit"}),
        ],
    );
    assert_eq!(replies[0]["context"], "image", "{replies:?}");
    assert_eq!(replies[0]["bytes"], json!([0xB8, 0xE7, 0x03, 0x00, 0x00]));
    assert_eq!(replies[0]["hex"], "B8 E7 03 00 00");
    assert_eq!(replies[1]["ok"], true, "{replies:?}");
    assert_eq!(replies[1]["patches"].as_array().unwrap().len(), 1);
    assert!(replies[2]["error"].is_string());

    // 2. Live read-only session rejects auto_assemble with code "read_only".
    let mut ro_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    ro_cmd.args([
        "--session",
        "--launch",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut ro = Interactive::start(ro_cmd);
    let ro_asm = ro.call(json!({"op":"assemble","address":0x1000,"instruction":"nop"}));
    assert_eq!(ro_asm["bytes"], json!([0x90]));
    assert_eq!(ro_asm["hex"], "90");
    let ro_aa = ro.call(json!({"op":"auto_assemble","script":"1000:\n  nop"}));
    assert_eq!(ro_aa["code"], "read_only", "{ro_aa}");
    assert_eq!(ro.call(json!({"op":"quit"})), json!({"quit":true}));
    ro.finish();

    // 3. Live writable session: auto_assemble with allow_code_patch: true patches & rolls back live r-xp code!
    let mut rw_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    rw_cmd.args([
        "--session",
        "--allow-write",
        "--launch",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut rw = Interactive::start(rw_cmd);

    let aob = rw.call(json!({
        "op": "aob_module",
        "module": "cheat-star-fixture",
        "pattern": "C3",
        "protection": "+X"
    }));
    let code_addr = aob["matches"][0]["address"]
        .as_u64()
        .expect("expected executable code address in fixture");

    let dis = rw.call(json!({"op":"disassemble","address":code_addr,"count":6}));
    let first_bytes: Vec<u8> = dis["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|i| {
            i["bytes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| b.as_u64().unwrap() as u8)
        })
        .take(6)
        .collect();
    assert_eq!(first_bytes.len(), 6);
    let orig_hex: String = first_bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ");

    let script = format!(
        "[ENABLE]\nassert({code_addr:X}, {orig_hex})\n{code_addr:X}:\n  mov eax, #999\n  ret\n[DISABLE]\n{code_addr:X}:\n  db {orig_hex}\n"
    );

    // Dry-run with allow_code_patch: true succeeds without mutating bytes.
    let chk = rw.call(json!({
        "op": "auto_assemble_check",
        "script": script,
        "enable": true,
        "allow_code_patch": true,
    }));
    assert_eq!(chk["ok"], true, "{chk}");
    assert_eq!(chk["patches"].as_array().unwrap().len(), 1);

    // Without allow_code_patch, PrivateData rejects r-xp code patch.
    let blocked = rw.call(json!({"op":"auto_assemble","script":script,"enable":true}));
    assert_eq!(blocked["code"], "missing", "{blocked}");

    // With allow_code_patch: true, patches live r-xp bytes cleanly!
    let applied = rw.call(json!({
        "op": "auto_assemble",
        "script": script,
        "enable": true,
        "allow_code_patch": true,
    }));
    assert_eq!(applied["patches"].as_array().unwrap().len(), 1, "{applied}");
    let after = rw.call(json!({"op":"disassemble","address":code_addr,"count":2}));
    assert_eq!(after["instructions"][0]["hex"], "B8 E7 03 00 00");
    assert_eq!(after["instructions"][1]["hex"], "C3");

    // [DISABLE] restores exact original bytes!
    let disabled = rw.call(json!({
        "op": "auto_assemble",
        "script": script,
        "enable": false,
        "allow_code_patch": true,
    }));
    assert_eq!(
        disabled["patches"].as_array().unwrap().len(),
        1,
        "{disabled}"
    );
    let restored_dis = rw.call(json!({"op":"disassemble","address":code_addr,"count":6}));
    let restored_bytes: Vec<u8> = restored_dis["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|i| {
            i["bytes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| b.as_u64().unwrap() as u8)
        })
        .take(6)
        .collect();
    assert_eq!(restored_bytes, first_bytes);

    assert_eq!(rw.call(json!({"op":"quit"})), json!({"quit":true}));
    rw.finish();
}

#[test]
fn cli_alloc_dealloc_code_cave_and_watchpoint_commands() {
    // 1. Offline image rejects alloc and watch_start with code "unsupported".
    let mut img_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    img_cmd.args(["--session", "--image", "tests/fixtures/bytes.json"]);
    let img_replies = replay(
        img_cmd,
        vec![
            json!({"op":"alloc","size":4096,"allow_code_patch":true}),
            json!({"op":"watch_start","address":0x1000,"kind":"write","size":4}),
            json!({"op":"watch_instruction_start","address":0x1000}),
            json!({"op":"commonality_scan","group1":[0x1000],"group2":[0x2000]}),
            json!({"op":"quit"}),
        ],
    );
    assert_eq!(img_replies[0]["code"], "unsupported", "{img_replies:?}");
    assert_eq!(img_replies[1]["code"], "unsupported", "{img_replies:?}");
    assert_eq!(img_replies[2]["code"], "unsupported", "{img_replies:?}");
    assert_eq!(img_replies[3]["code"], "unsupported", "{img_replies:?}");

    // 2. Live read-only session rejects alloc/dealloc with code "read_only" while watch_start works.
    let mut ro_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    ro_cmd.args([
        "--session",
        "--launch",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut ro = Interactive::start(ro_cmd);
    let ro_alloc = ro.call(json!({"op":"alloc","size":4096,"allow_code_patch":true}));
    assert_eq!(ro_alloc["code"], "read_only", "{ro_alloc}");
    let ro_dealloc = ro.call(json!({"op":"dealloc","address":0x1000,"allow_code_patch":true}));
    assert_eq!(ro_dealloc["code"], "read_only", "{ro_dealloc}");

    let score_scan = ro.first_score();
    let ro_score = score_scan["rows"][0]["address"].as_u64().unwrap();
    let ws = ro.call(json!({"op":"watch_start","address":ro_score,"kind":"write","size":4}));
    assert_eq!(ws["active"], true, "{ws}");
    let ws_dup = ro.call(json!({"op":"watch_start","address":ro_score,"kind":"write","size":4}));
    assert_eq!(ws_dup["code"], "busy", "{ws_dup}");
    let wis_busy = ro.call(json!({"op":"watch_instruction_start","address":ro_score}));
    assert_eq!(wis_busy["code"], "busy", "{wis_busy}");
    let wh = ro.call(json!({"op":"watch_hits"}));
    assert_eq!(wh["active"], true, "{wh}");
    let wstop = ro.call(json!({"op":"watch_stop"}));
    assert_eq!(wstop["active"], false, "{wstop}");

    // Find a valid instruction with a memory operand in the fixture's executable module
    // and exercise watch_instruction_start / hits / stop.
    let mods = ro.call(json!({"op":"modules"}));
    let main_base = mods["modules"][0]["base"].as_u64().unwrap();
    let dis = ro.call(json!({"op":"disassemble","address":main_base + 0x1000,"count":64}));
    let mem_insn_addr = dis["instructions"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find_map(|r| {
                let text = r["text"].as_str()?;
                (r["valid"].as_bool() == Some(true)
                    && (text.contains('[')
                        || text.starts_with("push ")
                        || text.starts_with("pop ")))
                .then(|| r["address"].as_u64())
                .flatten()
            })
        })
        .expect("memory-accessing instruction in fixture");
    let wis = ro.call(json!({"op":"watch_instruction_start","address":mem_insn_addr}));
    assert_eq!(wis["active"], true, "{wis}");
    assert_eq!(wis["instruction_address"], mem_insn_addr, "{wis}");
    let ws_busy = ro.call(json!({"op":"watch_start","address":ro_score,"kind":"write","size":4}));
    assert_eq!(ws_busy["code"], "busy", "{ws_busy}");
    let wih = ro.call(json!({"op":"watch_instruction_hits"}));
    assert_eq!(wih["active"], true, "{wih}");
    let wistop = ro.call(json!({"op":"watch_instruction_stop"}));
    assert_eq!(wistop["active"], false, "{wistop}");

    // Generate AOB and Code Injection templates via JSONL on the live fixture.
    let aob_tpl = ro.call(json!({
        "op": "injection_template",
        "address": mem_insn_addr,
        "kind": "aob",
    }));
    assert_eq!(aob_tpl["kind"], "aob", "{aob_tpl}");
    assert!(
        aob_tpl["script"]
            .as_str()
            .is_some_and(|s| s.contains("[ENABLE]") && s.contains("aobscanmodule(")),
        "{aob_tpl}"
    );
    let code_tpl = ro.call(json!({
        "op": "injection_template",
        "address": mem_insn_addr,
        "kind": "code",
    }));
    assert_eq!(code_tpl["kind"], "code", "{code_tpl}");
    assert!(
        code_tpl["script"]
            .as_str()
            .is_some_and(|s| s.contains("assert(") && s.contains("[DISABLE]")),
        "{code_tpl}"
    );

    // Commonality scan comparing two readable addresses in the live fixture.
    let comm = ro.call(json!({
        "op": "commonality_scan",
        "source": "RCX",
        "group1": [ro_score],
        "group2": [ro_score + 4],
        "size": 16,
    }));
    assert_eq!(comm["source_name"], "RCX", "{comm}");
    assert_eq!(comm["group1_count"], 1, "{comm}");
    assert_eq!(comm["group2_count"], 1, "{comm}");
    assert!(
        comm["matches"].as_array().is_some_and(|m| !m.is_empty()),
        "expected commonality matches between score and score+4: {comm}"
    );

    assert_eq!(ro.call(json!({"op":"quit"})), json!({"quit":true}));
    ro.finish();

    // 3. Live writable session: alloc/dealloc, multi-call AA code cave [ENABLE]/[DISABLE], and watchpoint mutual exclusion.
    let mut rw_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    rw_cmd.args([
        "--session",
        "--allow-write",
        "--launch",
        "--",
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]);
    let mut rw = Interactive::start(rw_cmd);

    // alloc without allow_code_patch is rejected.
    let no_opt = rw.call(json!({"op":"alloc","size":4096}));
    assert!(no_opt["error"].is_string(), "{no_opt}");

    // alloc with allow_code_patch: true succeeds, accepts writes, and dealloc without size frees it.
    let allocated = rw.call(json!({"op":"alloc","size":4096,"allow_code_patch":true}));
    let alloc_addr = allocated["address"].as_u64().expect("expected address");
    assert_eq!(allocated["size"], 4096);
    let freed = rw.call(json!({"op":"dealloc","address":alloc_addr,"allow_code_patch":true}));
    assert_eq!(freed["freed"], true, "{freed}");

    // Multi-call AA code cave [ENABLE] -> [DISABLE] via session allocation store.
    let aob = rw.call(json!({
        "op": "aob_module",
        "module": "cheat-star-fixture",
        "pattern": "C3",
        "protection": "+X"
    }));
    let code_addr = aob["matches"][0]["address"].as_u64().unwrap();
    let dis = rw.call(json!({"op":"disassemble","address":code_addr,"count":6}));
    let first_bytes: Vec<u8> = dis["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|i| {
            i["bytes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| b.as_u64().unwrap() as u8)
        })
        .take(5)
        .collect();
    let orig_hex: String = first_bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ");
    let cave_script = format!(
        "[ENABLE]\nalloc(cave, 2048, {code_addr:X})\nlabel(ret_site)\nassert({code_addr:X}, {orig_hex})\ncave:\n  nop\n  jmp ret_site\n{code_addr:X}:\n  jmp cave\nret_site:\n[DISABLE]\n{code_addr:X}:\n  db {orig_hex}\ndealloc(cave)\n"
    );
    let chk = rw.call(json!({
        "op": "auto_assemble_check",
        "script": cave_script,
        "enable": true,
        "allow_code_patch": true,
    }));
    assert_eq!(chk["ok"], true, "{chk}");
    let en = rw.call(json!({
        "op": "auto_assemble",
        "script": cave_script,
        "enable": true,
        "allow_code_patch": true,
    }));
    assert!(
        en["allocations"]["cave"][0].as_u64().is_some(),
        "expected cave allocation in {en}"
    );
    let dis_reply = rw.call(json!({
        "op": "auto_assemble",
        "script": cave_script,
        "enable": false,
        "allow_code_patch": true,
    }));
    assert_eq!(dis_reply["deallocated"], json!(["cave"]), "{dis_reply}");

    // Mutual exclusion: alloc returns code "busy" while watch_start is active.
    let score_scan = rw.first_score();
    let rw_score = score_scan["rows"][0]["address"].as_u64().unwrap();
    let ws = rw.call(json!({"op":"watch_start","address":rw_score,"kind":"write","size":4}));
    assert_eq!(ws["active"], true, "{ws}");
    let busy_alloc = rw.call(json!({"op":"alloc","size":4096,"allow_code_patch":true}));
    assert_eq!(busy_alloc["code"], "busy", "{busy_alloc}");
    let wstop = rw.call(json!({"op":"watch_stop"}));
    assert_eq!(wstop["active"], false, "{wstop}");

    assert_eq!(rw.call(json!({"op":"quit"})), json!({"quit":true}));
    rw.finish();
}

#[test]
fn cli_session_run_lua_preserves_read_only_code_and_rejects_spoofing() {
    let dir = tempfile::tempdir().unwrap();
    let cases = [
        ("pause.ct", "pause()"),
        ("unpause.ct", "unpause()"),
        ("patch.ct", "patchCode(0x1000, '2A', '90')"),
        ("full.ct", "fullAccess(0x1000, 4)"),
        ("cas.ct", "compareExchangeInteger(0x1000, 42, 99)"),
        ("spoof.ct", "error('read_only')"),
    ];
    let mut cmds = Vec::new();
    for (file, script) in cases {
        let path = dir.path().join(file);
        std::fs::write(
            &path,
            format!("<CheatTable><LuaScript><![CDATA[{script}]]></LuaScript></CheatTable>"),
        )
        .unwrap();
        cmds.push(json!({"op":"open","path":path.to_str().unwrap()}));
        cmds.push(json!({"op":"run_lua"}));
    }
    cmds.push(json!({"op":"quit"}));

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.args(["--session", "--image", "tests/fixtures/bytes.json"]);
    let replies = replay(cmd, cmds);

    // Every genuine ReadOnly violation must preserve "code": "read_only" across scope.raise.
    for (idx, (file, _)) in cases[..5].iter().enumerate() {
        let run_reply = &replies[idx * 2 + 1];
        assert_eq!(
            run_reply["code"], "read_only",
            "expected read_only code for {file}, got: {run_reply}"
        );
    }
    // User `error('read_only')` must NOT spoof AccessError::ReadOnly!
    let spoof_reply = &replies[5 * 2 + 1];
    assert_eq!(
        spoof_reply["code"], "request",
        "user error('read_only') spoofed read_only code: {spoof_reply}"
    );
}
