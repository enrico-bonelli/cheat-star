//! `cheat-star --mcp` driven like an agent would, on a live process.
#![cfg(target_os = "linux")]
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdout, Command, Stdio},
};

struct Pipe {
    child: Child,
    output: BufReader<ChildStdout>,
}

impl Pipe {
    fn start(command: &mut Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        Self { child, output }
    }

    fn send(&mut self, line: &str) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{line}").unwrap();
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        assert_ne!(self.output.read_line(&mut line).unwrap(), 0, "closed");
        line.trim_end().into()
    }

    fn ask(&mut self, line: &str) -> String {
        self.send(line);
        self.line()
    }

    fn json(&mut self, message: Value) -> Value {
        serde_json::from_str(&self.ask(&message.to_string())).unwrap()
    }

    fn finish(mut self) {
        drop(self.child.stdin.take());
        assert!(self.child.wait().unwrap().success());
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn server(args: &[&str]) -> Pipe {
    // Never use a window that is open on this computer.
    server_near(args, "/nonexistent")
}

fn server_near(args: &[&str], folder: &str) -> Pipe {
    let mut command = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    command.arg("--mcp").args(args);
    let mut server = Pipe::start(command.env("XDG_RUNTIME_DIR", folder));
    let hello = server.json(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}));
    assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");
    server.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    server
}

impl Pipe {
    fn call(&mut self, name: &str, arguments: Value) -> Result<Value, String> {
        let answer = self.json(json!({"jsonrpc":"2.0","id":"a","method":"tools/call",
            "params":{"name":name,"arguments":arguments}}));
        let result = &answer["result"];
        let text = result["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{answer}"));
        if result["isError"] == true {
            return Err(text.into());
        }
        Ok(serde_json::from_str(text).unwrap())
    }

    fn ok(&mut self, name: &str, arguments: Value) -> Value {
        self.call(name, arguments)
            .unwrap_or_else(|e| panic!("{name}: {e}"))
    }
}

const FIXTURE: &str = "cheat-star-fixture";

/// Start a program that any other of this user may read, as with
/// ptrace_scope = 0. Otherwise Linux often only allows its ancestors.
const READABLE: &str = "import ctypes, os, sys
ctypes.CDLL(None).prctl(0x59616d61, ctypes.c_ulong(-1), 0, 0, 0)
os.execvp(sys.argv[1], sys.argv[1:])";

fn game() -> (Pipe, Value) {
    let mut game = Pipe::start(Command::new("python3").args([
        "-c",
        READABLE,
        env!("CARGO_BIN_EXE_cheat-star-fixture"),
    ]));
    let hello = serde_json::from_str(&game.line()).unwrap();
    (game, hello)
}

#[test]
fn an_agent_finds_a_value_and_writes_a_table() {
    let (mut game, hello) = game();
    let mut mcp = server(&["--process", FIXTURE]);
    let pid = game.child.id();
    let games = mcp.ok("list_games", json!({}));
    assert!(
        games["games"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["pid"] == pid),
        "{games}"
    );
    assert_eq!(mcp.ok("connect", json!({"pid":pid}))["bits"], 64);

    let first = mcp.ok("first_scan", json!({"kind":"I32","value":"713942875"}));
    assert!(first["count"].as_u64().unwrap() >= 1);
    assert_eq!(game.ask("SET score 4242"), "OK");
    let found = mcp.ok("next_scan", json!({"filter":"exact","value":"4242"}));
    assert_eq!(found["count"], 1, "{found}");
    let score = found["results"][0]["address"].as_str().unwrap().to_owned();
    let place = found["results"][0]["module"].as_str().unwrap().to_owned();
    let real = hello["fields"]["score"].as_str().unwrap();
    assert_eq!(score, real.trim_start_matches("0x").to_uppercase());
    let read = mcp.ok(
        "read_memory",
        json!({"address":place,"kind":"I32","count":1}),
    );
    assert_eq!(read["rows"][0]["value"], "4242");
    // A wrong refinement keeps the scan.
    assert!(mcp.call("next_scan", json!({"filter":"exact"})).is_err());
    assert_eq!(mcp.ok("scan_results", json!({}))["count"], 1);

    mcp.ok(
        "start_watch",
        json!({"address":score,"access":"write","size":4}),
    );
    assert_eq!(game.ask("TOUCH"), "OK");
    let hits = mcp.ok("watch_results", json!({}));
    assert_eq!(hits["watching"], false);
    let writer = &hits["instructions"][0];
    let at = writer["address"].as_str().unwrap().to_owned();
    assert!(at.starts_with(FIXTURE), "{hits}");
    let code = mcp.ok("disassemble", json!({"address":at,"count":3}));
    let line = code["code"][0].as_str().unwrap();
    assert!(line.starts_with(&at), "{line}");
    assert!(
        line.contains(writer["instruction"].as_str().unwrap()),
        "{line}"
    );

    let made = mcp.ok("injection_template", json!({"address":at}));
    let script = made["script"].as_str().unwrap();
    let check = mcp.ok("check_script", json!({"script":script}));
    assert_eq!(check["ok"], true, "{check}");
    assert!(!check["would_write"].as_array().unwrap().is_empty());
    let broken = mcp.ok(
        "check_script",
        json!({"script":"[ENABLE]\nnonsense eax\n[DISABLE]\n"}),
    );
    assert_eq!(broken["ok"], false);

    let added = mcp.ok(
        "add_address",
        json!({"name":"Score","address":place,"kind":"I32"}),
    );
    assert_eq!(added["now"]["value"], "4243", "{added}");
    let entry = mcp.ok("add_script", json!({"name":"No score","script":"[ENABLE]"}));
    mcp.ok(
        "edit_entry",
        json!({"entry":entry["entry"],"script":script}),
    );
    let wrong = json!({"name":"Wrong","address":"nogame.exe+10","kind":"I32"});
    assert!(mcp.call("add_address", wrong).is_err());
    assert_eq!(mcp.ok("status", json!({}))["table_entries"], 2);
    // Offsets are given in reading order and stored the way Cheat Engine does.
    let root = hello["fields"]["chain_root"].as_str().unwrap();
    let chain = mcp.ok(
        "add_address",
        json!({"name":"Chain","address":root,"kind":"I32","offsets":["20","18"]}),
    );
    assert!(chain["now"]["value"].is_string(), "{chain}");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("made.CT");
    mcp.ok("save_table", json!({"path":path}));
    let again = mcp.call("save_table", json!({"path":path})).unwrap_err();
    assert!(again.contains("new file name"), "{again}");
    let other = dir.path().join("script.sh");
    assert!(mcp.call("save_table", json!({"path":other})).is_err());
    let table = cheat_star::Table::open(&path).unwrap();
    assert_eq!(table.entries[0].description.value, "Score");
    assert_eq!(table.entries[1].script.as_deref(), Some(script));
    let shown = mcp.ok("read_table", json!({"entry":1}));
    assert_eq!(shown["script"], script);

    // The game was only read.
    assert_eq!(game.ask("READ score"), "4243");
    assert_eq!(game.ask("QUIT"), "OK");
    game.child.wait().unwrap();
    let closed = mcp
        .call("first_scan", json!({"kind":"I32","value":"1"}))
        .unwrap_err();
    assert!(closed.contains("The game was closed"), "{closed}");
    assert_eq!(mcp.ok("status", json!({}))["game"], Value::Null);
    mcp.finish();
}

#[test]
fn only_games_and_programs_named_by_the_user_can_be_opened() {
    let (game, _) = game();
    let mut mcp = server(&[]);
    let pid = game.child.id();
    let games = mcp.ok("list_games", json!({}));
    assert!(
        games["games"]
            .as_array()
            .unwrap()
            .iter()
            .all(|g| g["pid"] != pid)
    );
    let refused = mcp.call("connect", json!({"pid":pid})).unwrap_err();
    assert!(refused.contains("--process"), "{refused}");
    assert!(mcp.call("read_memory", json!({"address":"1000"})).is_err());
    mcp.finish();
}

/// Version 2026-07-28 has no handshake: every request names its version.
#[test]
fn both_protocol_generations_and_wrong_messages_are_answered() {
    let mut command = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    let mut mcp = Pipe::start(command.arg("--mcp").env("XDG_RUNTIME_DIR", "/nonexistent"));
    let request = |method: &str, version: &str, params: Value| {
        let mut params = params;
        params["_meta"] = json!({"io.modelcontextprotocol/protocolVersion":version,
            "io.modelcontextprotocol/clientCapabilities":{}});
        json!({"jsonrpc":"2.0","id":7,"method":method,"params":params})
    };
    let now = "2026-07-28";
    let found = mcp.json(request("server/discover", now, json!({})));
    assert_eq!(found["id"], 7);
    assert_eq!(found["result"]["supportedVersions"], json!([now]));
    let list = mcp.json(request("tools/list", now, json!({})));
    assert_eq!(list["result"]["resultType"], "complete");
    assert!(list["result"]["ttlMs"].is_u64());
    let called = mcp.json(request("tools/call", now, json!({"name":"status"})));
    assert_eq!(called["result"]["isError"], false, "{called}");

    let mut code = |message: Value| mcp.json(message)["error"]["code"].clone();
    assert_eq!(code(request("tools/list", "2099-01-01", json!({}))), -32022);
    assert_eq!(
        code(request("tools/call", now, json!({"name":"rm"}))),
        -32602
    );
    assert_eq!(code(request("prompts/list", now, json!({}))), -32601);
    let bare = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
    assert_eq!(code(bare.clone()), -32602);
    assert_eq!(code(json!([bare])), -32600);
    let broken: Value = serde_json::from_str(&mcp.ask("{oops")).unwrap();
    // The client can tell which of its requests was wrong.
    for wrong in [
        json!({"jsonrpc":"2.0","id":8}),
        json!({"id":8,"method":"ping"}),
        json!({"jsonrpc":"2.0","id":8,"method":"ping","params":[]}),
    ] {
        let answer = mcp.json(wrong);
        assert_eq!(answer["id"], 8);
        assert!(answer["error"]["code"].is_i64(), "{answer}");
    }
    // A message that is too long does not end the server.
    let long = json!({"jsonrpc":"2.0","id":9,"method":"ping","params":{"x":"y".repeat(3 << 20)}});
    assert_eq!(mcp.json(long)["error"]["code"], -32600);
    assert_eq!(broken["error"]["code"], -32700);

    // An unknown old version is answered with one that is supported.
    let old = mcp.json(json!({"jsonrpc":"2.0","id":2,"method":"initialize",
        "params":{"protocolVersion":"1999-01-01","capabilities":{}}}));
    assert_eq!(old["result"]["protocolVersion"], "2025-11-25");
    let list = mcp.json(json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}));
    assert!(list["result"]["tools"].as_array().unwrap().len() > 10);
    assert!(list["result"]["resultType"].is_null());
    mcp.finish();
}

/// Address, length and original bytes of the instruction that adds a point.
fn score_writer(mcp: &mut Pipe, game: &mut Pipe, score: &str) -> (String, usize, String) {
    let watch = json!({"address":score,"access":"write","size":4});
    mcp.ok("start_watch", watch);
    assert_eq!(game.ask("TOUCH"), "OK");
    let hits = mcp.ok("watch_results", json!({}));
    let at = hits["instructions"][0]["address"].as_str().unwrap();
    let code = mcp.ok("disassemble", json!({"address":at,"count":1}));
    let line = code["code"][0].as_str().unwrap().to_owned();
    let hex: String = line.split(" | ").nth(1).unwrap().replace(' ', "");
    let bytes: Vec<&str> = (0..hex.len()).step_by(2).map(|i| &hex[i..i + 2]).collect();
    (at.into(), bytes.len(), bytes.join(" "))
}

fn place(hello: &Value, field: &str) -> String {
    let at = hello["fields"][field].as_str().unwrap();
    at.trim_start_matches("0x").to_uppercase()
}

#[test]
fn an_agent_examines_structures_pointers_and_tables() {
    let (mut game, hello) = game();
    let mut mcp = server(&["--process", FIXTURE]);
    mcp.ok("connect", json!({"pid":game.child.id()}));
    let score = place(&hello, "score");

    // Scans: undo, options and groups.
    mcp.ok(
        "first_scan",
        json!({"kind":"I32","value":"713942875","every_byte":true}),
    );
    let before = mcp.ok("scan_results", json!({}))["count"].clone();
    let none = mcp.ok("next_scan", json!({"filter":"exact","value":"1"}));
    assert_eq!(none["count"], 0);
    assert_eq!(mcp.ok("undo_scan", json!({}))["count"], before);
    assert!(mcp.call("undo_scan", json!({})).is_err());
    let group = mcp.ok("group_scan", json!({"group":"4:713942875"}));
    let found = |answer: &Value| {
        let rows = answer["results"].as_array().unwrap();
        rows.iter().any(|r| r["address"] == score)
    };
    assert!(found(&group), "{group}");
    assert_eq!(game.ask("SET score 4242"), "OK");
    let left = mcp.ok("group_scan", json!({"group":"4:4242","refine":true}));
    assert!(found(&left), "{left}");
    assert_eq!(mcp.ok("scan_results", json!({}))["count"], before);

    let marker = "DE AD 42 19 7E C3 ?? A8 11 9F 6B 04 E2 3C 8D 77";
    let all = mcp.ok("find_bytes", json!({"pattern":marker}));
    let one = mcp.ok("find_bytes", json!({"pattern":marker,"module":FIXTURE}));
    let places = all["places"].as_array().unwrap();
    assert!(places.contains(&one["places"][0]), "{all} {one}");

    // Which addresses an instruction uses.
    let (at, ..) = score_writer(&mut mcp, &mut game, &score);
    mcp.ok("start_instruction_watch", json!({"address":at}));
    let busy = json!({"address":score,"access":"write","size":4});
    assert!(mcp.call("start_watch", busy).is_err());
    assert_eq!(game.ask("TOUCH"), "OK");
    let used = mcp.ok("watch_results", json!({}));
    assert_eq!(used["addresses"][0]["address"], score, "{used}");
    assert_eq!(used["watching"], false);

    // Pointers and structures.
    let root = place(&hello, "chain_root");
    let shown = mcp.ok("read_structure", json!({"address":root,"size":8}));
    let outer = shown["fields"][0]["pointer_to"]
        .as_str()
        .unwrap()
        .to_owned();
    let shown = mcp.ok("read_structure", json!({"address":outer,"size":40}));
    let inner = shown["fields"][8]["pointer_to"]
        .as_str()
        .unwrap()
        .to_owned();
    let target = format!("{:X}", u64::from_str_radix(&inner, 16).unwrap() + 0x18);
    let paths = mcp.ok(
        "pointer_scan",
        json!({"address":target,"max_depth":2,"max_offset":64}),
    );
    let paths = paths["paths"].as_array().unwrap();
    let path = paths.iter().find(|p| p["offsets"] == json!(["20", "18"]));
    assert!(path.is_some(), "{paths:?}");
    let moved = game.ask("REBUILD_CHAIN");
    let moved = moved.split("0x").nth(1).unwrap();
    assert!(
        mcp.call("pointer_rescan", json!({"address":score}))
            .is_err()
    );
    let left = mcp.ok("pointer_rescan", json!({"address":moved}));
    let index = &left["paths"][0]["index"];
    let chain = mcp.ok(
        "add_pointer",
        json!({"index":index,"name":"Chain","kind":"I32"}),
    );
    assert!(chain["now"]["value"].is_string(), "{chain}");
    let same = json!({"group1":[outer],"group2":[inner],"size":32});
    let compared = mcp.ok("compare_groups", same);
    assert!(compared["fields"].is_array(), "{compared}");

    // Edit the table.
    mcp.ok(
        "add_address",
        json!({"name":"Score","address":score,"kind":"I32"}),
    );
    let script = "[ENABLE]\nregistersymbol(x)\n[DISABLE]\n";
    mcp.ok("add_script", json!({"name":"Script","script":script}));
    let group = mcp.ok("group_entries", json!({"entries":[0,1],"name":"Values"}));
    assert_eq!(group["entry"], 0);
    let edit = json!({"entry":2,"name":"Points","kind":"U32",
        "hotkeys":[{"keys":[17,112],"action":"set_value","value":"9"}]});
    let edited = mcp.ok("edit_entry", edit);
    assert_eq!(edited["name"], "Points", "{edited}");
    assert_eq!(edited["now"]["value"], "4244");
    assert_eq!(edited["hotkeys"][0]["action"], "set_value");
    // A wrong part changes nothing.
    let wrong = json!({"entry":2,"name":"Wrong","offsets":["zz"]});
    assert!(mcp.call("edit_entry", wrong).is_err());
    let no_value = json!({"entry":2,"hotkeys":[{"keys":[112],"action":"set_value"}]});
    assert!(mcp.call("edit_entry", no_value).is_err());
    assert_eq!(mcp.ok("read_table", json!({"entry":2}))["name"], "Points");
    mcp.ok("move_entries", json!({"entries":[1]}));
    mcp.ok("table_lua", json!({"script":"print('hello')"}));
    assert_eq!(mcp.ok("table_lua", json!({}))["script"], "print('hello')");
    // An address that a script registers later.
    let later = mcp.ok(
        "add_address",
        json!({"name":"Later","address":"base_ptr+8","kind":"I32"}),
    );
    assert!(later["note"].is_string(), "{later}");

    let dir = tempfile::tempdir().unwrap();
    let (old, new) = (dir.path().join("old.CT"), dir.path().join("new.CT"));
    mcp.ok("save_table", json!({"path":old}));
    assert_eq!(mcp.ok("status", json!({}))["unsaved_changes"], false);
    let list = mcp.ok("read_table", json!({}));
    let entries = list["entries"].as_array().unwrap();
    let names: Vec<&str> = entries
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Values", "Points", "Script", "Chain", "Later"]);
    mcp.ok("delete_entries", json!({"entries":[0]}));
    let unsaved = mcp.call("open_table", json!({"path":old})).unwrap_err();
    assert!(unsaved.contains("unsaved"), "{unsaved}");
    mcp.ok("save_table", json!({"path":new}));
    let changes = mcp.ok("compare_tables", json!({"before":old,"after":new}));
    assert_eq!(changes["count"], 2, "{changes}");
    assert_eq!(mcp.ok("open_table", json!({"path":old}))["entries"], 5);
    let report = mcp.ok("repair_table", json!({}));
    assert_eq!(report["changed_entries"], 0, "{report}");

    // Nothing here may change the game.
    for (tool, arguments) in [
        ("write_value", json!({"entry":1,"value":"1"})),
        ("freeze", json!({"entry":1})),
        ("activate_script", json!({"entry":2})),
        ("run_lua", json!({"code":"print(1)"})),
        ("list_classes", json!({})),
    ] {
        let refused = mcp.call(tool, arguments).unwrap_err();
        assert!(refused.contains("--allow-write"), "{refused}");
    }
    assert_eq!(game.ask("READ score"), "4244");
    mcp.finish();
}

#[test]
fn an_agent_changes_the_game_and_leaves_it_as_it_was() {
    let (mut game, hello) = game();
    let mut mcp = server(&["--allow-write", "--process", FIXTURE]);
    mcp.ok("connect", json!({"pid":game.child.id()}));
    let score = place(&hello, "score");
    let (at, length, bytes) = score_writer(&mut mcp, &mut game, &score);

    let by_address = json!({"address":score,"kind":"I32","value":"500"});
    mcp.ok("write_value", by_address);
    assert_eq!(game.ask("READ score"), "500");
    mcp.ok(
        "add_address",
        json!({"name":"Score","address":score,"kind":"I32"}),
    );
    mcp.ok("write_value", json!({"entry":0,"value":"600"}));
    assert_eq!(game.ask("READ score"), "600");

    mcp.ok("freeze", json!({"entry":0}));
    assert!(mcp.call("delete_entries", json!({"entries":[0]})).is_err());
    assert_eq!(game.ask("SET score 1"), "OK");
    let frozen = |game: &mut Pipe| {
        (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            game.ask("READ score") == "600"
        })
    };
    assert!(frozen(&mut game));
    assert_eq!(
        mcp.ok("status", json!({}))["frozen_entries"][0]["value"],
        "600"
    );
    mcp.ok("unfreeze", json!({"entry":0}));
    assert_eq!(game.ask("SET score 10"), "OK");

    // A script in assembler that keeps the score as it is.
    let nops = vec!["90"; length].join(" ");
    // Names with other characters than letters need quotes in scripts.
    let (module, offset) = at.split_once('+').unwrap();
    let at = format!("\"{module}\"+{offset}");
    let keep = format!("[ENABLE]\n{at}:\ndb {nops}\n[DISABLE]\n{at}:\ndb {bytes}\n");
    mcp.ok("add_script", json!({"name":"Keep","script":keep}));
    let active = mcp.ok("activate_script", json!({"entry":1}));
    assert_eq!(active["active_entries"], json!([1]));
    assert_eq!(game.ask("TOUCH"), "OK");
    assert_eq!(game.ask("READ score"), "10");
    assert!(mcp.call("activate_script", json!({"entry":1})).is_err());
    for (tool, arguments) in [
        (
            "edit_entry",
            json!({"entry":1,"script":"[ENABLE]\n[DISABLE]\n"}),
        ),
        ("delete_entries", json!({"entries":[1]})),
        ("table_lua", json!({"script":"x = 1"})),
    ] {
        let refused = mcp.call(tool, arguments).unwrap_err();
        assert!(refused.contains("active"), "{refused}");
    }
    // Saving and moving entries must not lose track of it.
    let dir = tempfile::tempdir().unwrap();
    mcp.ok("save_table", json!({"path":dir.path().join("a.CT")}));
    mcp.ok("group_entries", json!({"entries":[0],"name":"Values"}));
    assert_eq!(mcp.ok("status", json!({}))["active_entries"], json!([2]));
    mcp.ok("deactivate_script", json!({"entry":2}));
    assert_eq!(game.ask("TOUCH"), "OK");
    assert_eq!(game.ask("READ score"), "11");

    // One with Lua, which stays active in the same Lua state.
    let lua = format!(
        "[ENABLE]\n{{$lua}}\nif syntaxcheck then return end\nold = readInteger(0x{score})\nwriteInteger(0x{score}, 77)\nprint('on')\n[DISABLE]\n{{$lua}}\nif syntaxcheck then return end\nwriteInteger(0x{score}, old)\n"
    );
    let entry = mcp.ok("add_script", json!({"name":"Lua","script":lua}))["entry"].clone();
    let active = mcp.ok("activate_script", json!({"entry":entry}));
    assert_eq!(active["messages"], json!(["on"]), "{active}");
    assert_eq!(game.ask("READ score"), "77");
    mcp.ok("deactivate_script", json!({"entry":entry}));
    assert_eq!(game.ask("READ score"), "11");
    let failing = "[ENABLE]\n{$lua}\nerror('no')\n[DISABLE]\n";
    let bad = mcp.ok("add_script", json!({"name":"Bad","script":failing}))["entry"].clone();
    let error = mcp
        .call("activate_script", json!({"entry":bad}))
        .unwrap_err();
    assert!(error.contains("no"), "{error}");
    let code = format!("print(readInteger(0x{score}))");
    assert_eq!(mcp.ok("run_lua", json!({"code":code}))["output"], "11");

    // Closing the server restores the game.
    mcp.ok("activate_script", json!({"entry":2}));
    mcp.ok("activate_script", json!({"entry":entry}));
    mcp.ok("freeze", json!({"entry":1}));
    mcp.finish();
    assert_eq!(game.ask("READ score"), "11");
    assert_eq!(game.ask("TOUCH"), "OK");
    assert_eq!(game.ask("READ score"), "12");
}

/// Needs `mono` and `mcs`, like tests/mono_live.rs.
#[test]
fn an_agent_reads_classes() {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("arena.exe");
    let built = Command::new("mcs")
        .arg(format!("-out:{}", program.display()))
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/mono.cs"
        ))
        .status();
    if !built.is_ok_and(|s| s.success()) {
        eprintln!("Skipped: mcs is not installed");
        return;
    }
    let mut game = Pipe::start(
        Command::new("python3")
            .args(["-c", READABLE, "mono"])
            .arg(&program),
    );
    assert_eq!(game.line(), "ready");
    let mut mcp = server(&[
        "--allow-write",
        "--process",
        "mono",
        "--process",
        "mono-sgen",
    ]);
    mcp.ok("connect", json!({"pid":game.child.id()}));
    let other = mcp.ok("list_classes", json!({}));
    assert!(
        other["assemblies"]
            .as_array()
            .unwrap()
            .contains(&json!("arena")),
        "{other}"
    );
    let list = mcp.ok(
        "list_classes",
        json!({"assembly":"arena","filter":"PLAYER"}),
    );
    assert!(
        list["classes"]
            .as_array()
            .unwrap()
            .contains(&json!("Arena.Player")),
        "{list}"
    );
    let field = |class: &Value, name: &str| {
        let fields = class["fields"].as_array().unwrap();
        let mut found = fields.iter().filter(|f| f["name"] == name);
        found.next().unwrap_or_else(|| panic!("{class}")).clone()
    };
    let class = mcp.ok("read_class", json!({"class":"Arena.Player"}));
    assert_eq!(field(&class, "coins")["value"], "77", "{class}");
    let player = field(&class, "instance")["value"]
        .as_str()
        .unwrap()
        .to_owned();
    let objects = mcp.ok("find_objects", json!({"class":"Arena.Player"}));
    assert!(
        objects["objects"]
            .as_array()
            .unwrap()
            .contains(&json!(player)),
        "{objects}"
    );
    let object = mcp.ok(
        "read_class",
        json!({"class":"Arena.Player","object":player}),
    );
    assert_eq!(field(&object, "health")["value"], "100", "{object}");
    assert_eq!(field(&object, "speed")["value"], "2.5", "{object}");
    let wrong = json!({"class":"Arena.Player+Bag","object":player});
    assert!(mcp.call("read_class", wrong).is_err());
    let code = mcp.ok(
        "method_code",
        json!({"class":"Arena.Player","method":"Spend"}),
    );
    assert!(!code["code"].as_array().unwrap().is_empty(), "{code}");
    mcp.finish();
}

/// The window itself is tested in src/desktop/agent.rs.
#[test]
fn calls_go_to_an_open_window() {
    use std::os::unix::net::UnixListener;
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("cheat-star-agent.sock");
    let folder = dir.path().to_str().unwrap();
    // Opened after the agent has started.
    let mut mcp = server_near(&[], folder);
    let window = UnixListener::bind(&socket).unwrap();
    let answers = std::thread::spawn(move || {
        let (mut stream, _) = window.accept().unwrap();
        let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
        let mut calls = Vec::new();
        for failed in [false, true] {
            let call: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
            calls.push(call);
            writeln!(stream, "{}", json!({"text":"{}","failed":failed})).unwrap();
        }
        calls
    });
    mcp.ok("status", json!({}));
    assert!(mcp.call("save_table", json!({"path":"a.CT"})).is_err());
    let calls = answers.join().unwrap();
    assert_eq!(calls[0], json!({"name":"status","arguments":{}}));
    let path = calls[1]["arguments"]["path"].as_str().unwrap();
    assert!(path.starts_with('/') && path.ends_with("/a.CT"), "{path}");
    // The agent never goes on behind the back of the user.
    let ended = mcp.call("list_games", json!({})).unwrap_err();
    assert!(ended.contains("window"), "{ended}");
    let ended = mcp.call("list_games", json!({})).unwrap_err();
    assert!(ended.contains("switch AI on"), "{ended}");
    mcp.finish();
}

#[test]
fn reads_what_the_author_of_a_table_explains() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("other.CT");
    let items: String = (1..150).map(|i| format!("{i}:Item {i}\n")).collect();
    let entry = |id: u32, more: &str| {
        format!(
            "<CheatEntry><ID>{id}</ID><Description>\"E{id}\"</Description>{more}<VariableType>4 Bytes</VariableType><Address>1000</Address></CheatEntry>"
        )
    };
    let list = format!("<DropDownList>0:None\n{items}</DropDownList>");
    let link = "<DropDownListLink>E1</DropDownListLink>";
    std::fs::write(
        &path,
        format!(
            "<CheatTable><CheatEntries>{}{}</CheatEntries><LuaScript><LuaScriptEntry Name=\"Main\">a = 1\nb = 2</LuaScriptEntry><LuaScriptEntry Name=\"More\">c = 3</LuaScriptEntry></LuaScript><Comments>Load a save first.</Comments></CheatTable>",
            entry(1, &list),
            entry(2, link)
        ),
    )
    .unwrap();
    let mut mcp = server(&[]);
    mcp.ok("open_table", json!({"path":path}));
    let table = mcp.ok("read_table", json!({}));
    assert_eq!(table["comments"], "18 characters");
    assert_eq!(table["table_lua"], "17 characters");
    let comments = mcp.ok("read_table", json!({"comments":true}));
    assert_eq!(comments, json!({"comments":"Load a save first."}));
    // Also through a link to the list of another entry.
    for entry in [0, 1] {
        let shown = mcp.ok("read_table", json!({"entry":entry}));
        assert_eq!(shown["choices"][0], json!({"value":"0","name":"None"}));
        assert_eq!(shown["choices_count"], 150);
        let next = shown["next_offset"].clone();
        let rest = mcp.ok("read_table", json!({"entry":entry,"offset":next}));
        assert_eq!(rest["choices"].as_array().unwrap().len(), 50);
        assert!(rest["next_offset"].is_null());
    }
    let lua = mcp.ok("table_lua", json!({}));
    assert_eq!(lua["script"], "a = 1\nb = 2\nc = 3");
    assert_eq!(lua["tabs"][1], json!({"name":"More","first_line":3}));
    assert!(mcp.call("table_lua", json!({"script":"x"})).is_err());
    // Saving a copy keeps the comments.
    let copy = dir.path().join("copy.CT");
    mcp.ok("save_table", json!({"path":copy}));
    assert!(
        std::fs::read_to_string(&copy)
            .unwrap()
            .contains("Load a save first.")
    );
    mcp.finish();
}

#[test]
fn an_agent_debugs_the_game() {
    let (mut game, hello) = game();
    let mut mcp = server(&["--allow-write", "--process", FIXTURE]);
    mcp.ok("connect", json!({"pid":game.child.id()}));
    let score = place(&hello, "score");
    let (at, ..) = score_writer(&mut mcp, &mut game, &score);
    assert!(mcp.call("debugger_state", json!({})).is_err());
    let data = json!({"addresses":["1000"]});
    assert!(mcp.call("set_breakpoints", data).is_err());
    let set = mcp.ok("set_breakpoints", json!({"addresses":[at]}));
    assert_eq!(set["state"], "running", "{set}");
    assert!(mcp.call("debugger_run", json!({"action":"into"})).is_err());

    game.send("TOUCH");
    let hit = mcp.ok("debugger_state", json!({"wait_seconds":20}));
    assert_eq!(
        (&hit["reason"], &hit["at"]),
        (&json!("breakpoint"), &json!(at)),
        "{hit}"
    );
    assert_eq!(hit["breakpoints"][0], json!({"address":at,"hits":1}));
    assert!(hit["code"][0].as_str().unwrap().starts_with(&at));
    assert!(!hit["stack"].as_array().unwrap().is_empty());
    // The memory can be examined meanwhile, but scripts have to wait.
    mcp.ok("read_memory", json!({"address":score,"kind":"I32"}));
    assert_eq!(mcp.ok("status", json!({}))["debugging"], true);
    let lua = mcp.call("run_lua", json!({"code":"print(1)"})).unwrap_err();
    assert!(lua.contains("stop_debugger"), "{lua}");

    let ran = mcp.ok("debugger_run", json!({"action":"into","count":5}));
    let steps = ran["steps"].as_array().unwrap();
    assert_eq!((steps.len(), &ran["reason"]), (5, &json!("step")), "{ran}");
    assert_eq!(steps[0]["at"], json!(at));
    assert!(steps.iter().all(|s| s["changed"].is_object()), "{ran}");

    let old = ran["registers"]["r15"].as_str().unwrap().to_owned();
    let change = json!({"register":"r15","value":"1234"});
    let changed = mcp.ok("set_register", change);
    assert_eq!(changed["registers"]["r15"], "1234");
    assert!(
        mcp.call("set_register", json!({"register":"eax","value":"1"}))
            .is_err()
    );
    mcp.ok("set_register", json!({"register":"r15","value":old}));

    mcp.ok("debugger_run", json!({"action":"continue"}));
    assert_eq!(game.line(), "OK");
    let paused = mcp.ok("debugger_run", json!({"action":"pause"}));
    assert_eq!(paused["reason"], "pause", "{paused}");
    assert_eq!(mcp.ok("stop_debugger", json!({}))["stopped"], true);
    assert_eq!(game.ask("TOUCH"), "OK");
    mcp.ok("run_lua", json!({"code":"print(1)"}));

    // An agent that leaves, or is ended, does not leave the game paused.
    mcp.ok("set_breakpoints", json!({"addresses":[]}));
    mcp.ok("debugger_run", json!({"action":"pause"}));
    let id = mcp.child.id().to_string();
    assert!(Command::new("kill").arg(id).status().unwrap().success());
    assert!(mcp.child.wait().unwrap().success());
    assert_eq!(game.ask("TOUCH"), "OK");
}

/// A server that may change the game, and an active script that sets the
/// score to 777. Returns the score of before.
fn changed_game() -> (Pipe, Pipe, String) {
    let (mut game, hello) = game();
    let mut mcp = server(&["--allow-write", "--process", FIXTURE]);
    mcp.ok("connect", json!({"pid":game.child.id()}));
    let score = place(&hello, "score");
    let before = game.ask("READ score");
    let script = format!(
        "[ENABLE]\nalloc(cave,64)\nregistersymbol(cave)\n{score}:\ndd #777\n[DISABLE]\n{score}:\ndd #{before}\nunregistersymbol(cave)\ndealloc(cave)\n"
    );
    mcp.ok("add_script", json!({"name":"Score","script":script}));
    mcp.ok("activate_script", json!({"entry":0}));
    assert_eq!(game.ask("READ score"), "777");
    (game, mcp, before)
}

#[test]
fn a_signal_also_restores_the_game() {
    for signal in ["TERM", "INT", "HUP"] {
        let (mut game, mut mcp, before) = changed_game();
        // Old Windows games have their values in executable memory.
        let cave = json!({"address":"cave+8","kind":"I32","value":"5"});
        mcp.ok("write_value", cave);
        let read = mcp.ok(
            "read_memory",
            json!({"address":"cave+8","kind":"I32","count":1}),
        );
        assert_eq!(read["rows"][0]["value"], "5");
        let watch = json!({"address":"cave+8","access":"write","size":4});
        mcp.ok("start_watch", watch);
        let mut quit = Command::new("kill");
        quit.args([format!("-{signal}"), mcp.child.id().to_string()]);
        assert!(quit.status().unwrap().success());
        assert!(mcp.child.wait().unwrap().success(), "{signal}");
        assert_eq!(game.ask("READ score"), before, "{signal}");
        assert_eq!(game.ask("TOUCH"), "OK");
    }
}

#[test]
fn a_running_call_can_be_cancelled() {
    let (mut game, mut mcp, before) = changed_game();
    let endless = |id: u32| {
        json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"run_lua",
            "arguments":{"code":"while true do sleep(1) end"}}})
        .to_string()
    };
    mcp.send(&endless(41));
    // One that has not started yet.
    mcp.send(&endless(42));
    // Answered although a tool runs.
    let pong = mcp.json(json!({"jsonrpc":"2.0","id":43,"method":"ping"}));
    assert_eq!(pong["id"], 43);
    // Wrong ones are not answered as if they were right.
    mcp.send(r#"{"jsonrpc":"2.0","method":"ping"}"#);
    mcp.send(r#"{"jsonrpc":"2.0","id":45,"method":"ping","params":[]}"#);
    mcp.send(r#"{"id":46,"method":"ping"}"#);
    let started = std::time::Instant::now();
    for id in [42, 41] {
        let cancel =
            json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":id}});
        mcp.send(&cancel.to_string());
    }
    // Cancelled calls get no answer, so the next ones are for these.
    for (id, code) in [(45, -32602), (46, -32600)] {
        let wrong: Value = serde_json::from_str(&mcp.line()).unwrap();
        assert_eq!(wrong["id"], id, "{wrong}");
        assert_eq!(wrong["error"]["code"], code);
    }
    assert_eq!(mcp.ok("status", json!({}))["active_entries"], json!([0]));
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    // A signal does not wait for a running call.
    mcp.send(&endless(44));
    std::thread::sleep(std::time::Duration::from_millis(200));
    let id = mcp.child.id().to_string();
    assert!(Command::new("kill").arg(id).status().unwrap().success());
    assert!(mcp.child.wait().unwrap().success());
    assert!(started.elapsed() < std::time::Duration::from_secs(4));
    assert_eq!(game.ask("READ score"), before);
}

#[test]
fn another_table_ends_the_timers_of_the_first() {
    let (mut game, mut mcp, _) = changed_game();
    mcp.ok("deactivate_script", json!({"entry":0}));
    let hello = mcp.ok("read_table", json!({"entry":0}));
    let script = hello["script"].as_str().unwrap();
    let score = script
        .split(":\ndd")
        .next()
        .unwrap()
        .lines()
        .last()
        .unwrap();
    let lua = format!(
        "t = createTimer()\nt.Interval = 20\nt.OnTimer = function() writeInteger(0x{score}, readInteger(0x{score}) + 1) end"
    );
    mcp.ok("table_lua", json!({"script":lua}));
    mcp.ok("activate_script", json!({"entry":0}));
    let moves = |game: &mut Pipe| {
        let first = game.ask("READ score");
        std::thread::sleep(std::time::Duration::from_millis(400));
        first != game.ask("READ score")
    };
    assert!(moves(&mut game));
    mcp.ok("deactivate_script", json!({"entry":0}));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.CT");
    mcp.ok("save_table", json!({"path":path}));
    mcp.ok("open_table", json!({"path":path}));
    assert!(!moves(&mut game));
}

#[test]
fn nothing_changes_the_game_without_permission() {
    let (game, hello) = game();
    let mut mcp = server(&["--process", FIXTURE]);
    mcp.ok("connect", json!({"pid":game.child.id()}));
    let modules = mcp.ok("list_modules", json!({"filter":FIXTURE}));
    assert_eq!(modules["modules"][0]["name"], FIXTURE);
    let score = place(&hello, "score");
    mcp.ok(
        "add_address",
        json!({"name":"S","address":score,"kind":"I32"}),
    );
    let list = mcp.json(json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}));
    let hint = |name: &str, hint: &str| {
        let tools = list["result"]["tools"].as_array().unwrap();
        let tool = tools.iter().find(|t| t["name"] == name).unwrap();
        tool["annotations"][hint].as_bool().unwrap()
    };
    assert!(hint("read_memory", "readOnlyHint"));
    for name in ["start_watch", "connect", "open_table"] {
        assert!(!hint(name, "readOnlyHint"), "{name}");
    }
    assert!(hint("delete_entries", "destructiveHint"));
    for (name, arguments) in [
        ("write_value", json!({"entry":0,"value":"1"})),
        ("freeze", json!({"entry":0})),
        ("unfreeze", json!({})),
        ("activate_script", json!({"entry":0})),
        ("deactivate_script", json!({"entry":0})),
        ("run_lua", json!({"code":"print(1)"})),
        ("set_speed", json!({"speed":2})),
        ("set_breakpoints", json!({"addresses":[]})),
        ("list_classes", json!({})),
        ("read_class", json!({"class":"A"})),
        ("find_objects", json!({"class":"A"})),
        ("method_code", json!({"class":"A","method":"b"})),
    ] {
        let refused = mcp.call(name, arguments).unwrap_err();
        assert!(refused.contains("--allow-write"), "{name}: {refused}");
    }
    mcp.finish();
}
