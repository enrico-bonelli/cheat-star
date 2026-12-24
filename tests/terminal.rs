use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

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
    assert_eq!(r[4], json!({"context":"image","address":4100,"value":"40"}));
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
