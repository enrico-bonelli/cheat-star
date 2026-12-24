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
