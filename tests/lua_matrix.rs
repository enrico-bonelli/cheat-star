//! Replay the same synthetic table through the library, CLI and packaged CLI.
use cheat_star::{
    Table,
    lua::{Run, Session},
};
use serde_json::Value;
use std::process::Command;

const FIXTURE: &str = "tests/fixtures/lifecycle.xml";

fn table() -> Table {
    Table::parse(include_str!("fixtures/lifecycle.xml").to_owned()).unwrap()
}

fn run(t: &Table, advance_ms: u32) -> anyhow::Result<Run> {
    t.run_lua_selected(Session {
        id: Some("41@0".parse()?),
        allowed: &["41@1".parse()?, "41@2".parse()?],
        advance_ms,
        ..Session::default()
    })
}

#[test]
fn veto_reactivation_and_reverse_release_have_exact_order() {
    let report = run(&table(), 5).unwrap();
    assert_eq!(
        report.output,
        [
            "veto start\t0",
            "leaf on\t1\t0",
            "child on\t1\t0",
            "veto stop\t1",
            "key\t1\t1",
            "leaf off\t1\t1",
            "child off\t1\t1",
            "leaf on\t2\t2",
            "child on\t2\t2",
            "click\t2\t2",
            "tick\t2\t5",
            "key\t2\t5",
            "root off\t5",
            "child off\t2\t5",
            "leaf off\t2\t5",
            "final\tfalse\tfalse\tfalse",
        ]
    );
    // Visible child and leaf positions were swapped between activations.
    let transitions: Vec<_> = report
        .dependencies
        .iter()
        .map(|d| {
            assert_eq!(d.record_id, 41);
            assert_eq!(d.caller_id, d.caller_entry.map(|_| 41));
            (d.caller_entry, d.record_entry.unwrap(), d.active, d.cleanup)
        })
        .collect();
    assert_eq!(
        transitions,
        [
            (Some(1), 2, true, false),
            (Some(0), 1, true, false),
            (Some(1), 2, false, false),
            (Some(0), 1, false, false),
            (Some(1), 2, true, false),
            (Some(0), 1, true, false),
            (None, 1, false, true),
            (None, 2, false, true),
        ]
    );
    let keys = report.keyboard.unwrap();
    assert_eq!(
        (
            keys.created,
            keys.transitions,
            keys.callbacks,
            keys.suppressed
        ),
        (5, 6, 2, 0)
    );
    let timers = report.timers.unwrap();
    assert_eq!((timers.elapsed_ms, timers.callbacks), (5, 3));
    assert_eq!(report.virtual_ui.unwrap().events, 1);
    assert_eq!(report.chunks, 11);
    assert!(report.symbols.is_empty());
}

#[test]
fn early_release_preserves_primary_and_post_errors() {
    let err = run(&table(), 4).unwrap_err().to_string();
    let (main, secondary) = err.split_once("\nAlso failed: ").unwrap();
    assert!(
        main.contains("Cleanup Record #41@2 Disable: Disable block at line 23"),
        "{err}"
    );
    assert!(main.ends_with("leaf stopped before tick"), "{err}");
    assert!(
        secondary.starts_with("onMemRecPostExecute")
            && secondary.contains("leaf release notification"),
        "{err}"
    );
}

#[test]
fn timer_and_hotkey_cycle_uses_original_slots_after_reparenting() {
    let err = run(&table(), 6).unwrap_err().to_string();
    let mut rest = err.as_str();
    for part in [
        "Timer #5 at 6 ms",
        "OnTimer (Record #41@0",
        "Hotkey #5 at 6 ms",
        "OnHotkey (Record #41@2",
        "Record #41@1 Enable:",
        "Record #41@2 Enable:",
        "Cyclic activation of record #41@1 (41@1 -> 41@2 -> 41@1)",
    ] {
        (_, rest) = rest
            .split_once(part)
            .unwrap_or_else(|| panic!("missing {part} in {err}"));
    }
}

#[test]
fn plain_id_sessions_keep_the_compact_cycle_path() {
    let t = Table::parse(
        r#"<CheatTable><CheatEntries>
<CheatEntry><ID>7</ID><AssemblerScript>{$lua}
AddressList[1].Active=true</AssemblerScript></CheatEntry>
<CheatEntry><ID>8</ID><AssemblerScript>{$lua}
AddressList[0].Active=true</AssemblerScript></CheatEntry>
</CheatEntries></CheatTable>"#
            .to_owned(),
    )
    .unwrap();
    let err = t
        .run_lua_with_dependencies(Some(7), None, &[8])
        .unwrap_err()
        .to_string();
    assert!(err.contains("(7 -> 8 -> 7)"), "{err}");
}

type Outcome = Result<Value, String>;

// The AppImage runtime derives its extraction path from the image hash.
// Concurrent tests must never unpack into the same directory.
fn packaged(path: &std::ffi::OsStr, work: &tempfile::TempDir) -> Command {
    let mut cmd = Command::new(path);
    cmd.env("TMPDIR", work.path())
        .arg("--appimage-extract-and-run");
    cmd
}

fn library(t: &Table, ms: u32) -> Outcome {
    run(t, ms)
        .map(|report| serde_json::to_value(report).unwrap())
        .map_err(|e| format!("{e:#}"))
}

fn cli(mut command: Command, ms: u32) -> Outcome {
    let result = command
        .args([
            "--run-lua",
            FIXTURE,
            "41@0",
            "--allow-record",
            "41@1",
            "--allow-record",
            "41@2",
            "--advance-ms",
            &ms.to_string(),
        ])
        .output()
        .unwrap();
    let err = String::from_utf8(result.stderr).unwrap();
    if result.status.success() {
        assert!(err.is_empty(), "{err}");
        return Ok(serde_json::from_slice(&result.stdout).unwrap());
    }
    assert_eq!(result.status.code(), Some(1), "{err}");
    assert!(result.stdout.is_empty(), "partial report on failure");
    // Only the CLI adds the filename and a newline to the library error.
    Err(err
        .strip_prefix(&format!("{FIXTURE}: "))
        .unwrap_or_else(|| panic!("{err}"))
        .strip_suffix('\n')
        .unwrap()
        .to_owned())
}

#[test]
fn alternating_runs_match_the_cli_and_optional_appimage() {
    let t = table();
    let original = t.to_xml().unwrap();
    let image = std::env::var_os("CHEAT_STAR_TEST_APPIMAGE");
    let mut previous = std::collections::BTreeMap::new();
    for ms in [5, 4, 6, 4, 6, 5] {
        let expected = library(&t, ms);
        assert_eq!(expected.is_ok(), ms == 5, "{expected:?}");
        if let Some(first) = previous.insert(ms, expected.clone()) {
            assert_eq!(first, expected, "repeat at {ms} ms");
        }
        assert_eq!(t.to_xml().unwrap(), original);
        assert_eq!(
            cli(Command::new(env!("CARGO_BIN_EXE_cheat-star")), ms),
            expected,
            "CLI at {ms} ms"
        );
        if let Some(path) = &image {
            let work = tempfile::tempdir().unwrap();
            let command = packaged(path, &work);
            assert_eq!(cli(command, ms), expected, "AppImage at {ms} ms");
        }
    }
}

#[test]
fn group_roundtrip_and_veto_release_the_first_child() {
    const SOURCE: &str = include_str!("fixtures/group.xml");
    let mut t = Table::parse(SOURCE.into()).unwrap();
    assert_eq!(t.visible("", &t.initial_folds()), [0]);
    assert_eq!(t.visible("second", &t.initial_folds()), [0, 2]);
    assert!(
        t.run_lua(Some(10))
            .unwrap_err()
            .to_string()
            .contains("--allow-record")
    );
    let run = |t: &Table| {
        t.run_lua_selected(Session {
            id: Some("10@0".parse().unwrap()),
            allowed: &["11@1".parse().unwrap(), "11@2".parse().unwrap()],
            ..Default::default()
        })
    };
    for _ in 0..2 {
        let err = run(&t).unwrap_err().to_string();
        assert!(
            err.contains("vetoed by Record #11@2") && err.contains("verified rollback"),
            "{err}"
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("group.CT");
    t.save_copy(&path).unwrap();
    t.entries[2].description.value = "Ready".into();
    assert!(t.save_copy(&path).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), SOURCE);
    let path = dir.path().join("fixed.CT");
    t.save_copy(&path).unwrap();
    let t = Table::open(&path).unwrap();
    assert_eq!(
        t.to_xml().unwrap(),
        SOURCE.replace("\"Second\"", "\"Ready\"")
    );
    for _ in 0..2 {
        let r = run(&t).unwrap();
        assert_eq!(
            r.output,
            ["start first", "start second", "stop first", "stop second"]
        );
        assert_eq!(
            r.dependencies
                .iter()
                .map(|d| (d.record_entry.unwrap(), d.active, d.cleanup))
                .collect::<Vec<_>>(),
            [
                (1, true, false),
                (2, true, false),
                (1, false, false),
                (2, false, false)
            ]
        );
    }
}

#[test]
fn patterns_and_literal_rows_replay_in_library_cli_and_appimage() {
    let path = "tests/fixtures/bytes.xml";
    let file = "tests/fixtures/bytes.json";
    let t = Table::open(path.as_ref()).unwrap();
    let m = cheat_star::scan::MemoryImage::open(file.as_ref()).unwrap();
    for id in [41, 42, 41, 42] {
        let (report, after) = t.simulate_image(id.into(), &m, 0).unwrap();
        assert_eq!(report.writes.unwrap().operations, 2);
        if id == 41 {
            assert_eq!(report.output, ["enabled\t42", "disabled\t40"]);
        } else {
            assert_eq!(report.chunks, 0);
        }
        for image in [&m, &after] {
            assert_eq!(image.memory_page(0x1004).unwrap().byte(0x1004), Some(40));
        }
        let work = tempfile::tempdir().unwrap();
        let mut commands = vec![Command::new(env!("CARGO_BIN_EXE_cheat-star"))];
        if let Some(binary) = std::env::var_os("CHEAT_STAR_TEST_APPIMAGE") {
            commands.push(packaged(&binary, &work));
        }
        for mut command in commands {
            let result = command
                .args([
                    "--run-lua",
                    path,
                    &id.to_string(),
                    "--memory",
                    file,
                    "--simulate-writes",
                ])
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert_eq!(
                serde_json::from_slice::<Value>(&result.stdout).unwrap(),
                serde_json::to_value(&report).unwrap()
            );
        }
    }
}

#[test]
fn invalid_image_plans_fail_before_initialization() {
    let m = cheat_star::scan::MemoryImage::parse(include_bytes!("fixtures/bytes.json")).unwrap();
    for (row, reason) in [
        ("aobscan(Item, A3 71)", "pattern_ambiguous"),
        ("aobscan(Item, FF FF)", "pattern_missing"),
        ("aobscanmodule(Item,Other,01)", "unknown_module"),
        ("define(Item,1000)\ndefine(Item,1004)", "duplicate_define"),
        (
            "define(Item,Other)\ndefine(Other,Item)",
            "invalid_define_expression",
        ),
        ("Item: db 00\ndefine(Item,1000)", "unresolved_data_address"),
        ("1007: db 00 00", "missing_data_span"),
        ("1000: db 0?", "invalid_byte"),
        ("1004: db 11\n[DISABLE]\nnop", "unsupported"),
    ] {
        let t=Table::parse(format!("<CheatTable><LuaScript>error('initializer ran')</LuaScript><CheatEntries><CheatEntry><ID>3</ID><AssemblerScript>[ENABLE]\n{row}</AssemblerScript></CheatEntry></CheatEntries></CheatTable>")).unwrap();
        for _ in 0..2 {
            let e = t
                .run_lua_simulated(Some(3), &m, &[], 0)
                .unwrap_err()
                .to_string();
            assert!(
                e.contains(reason) && e.contains("3@0") && e.contains("line"),
                "{row} {e}"
            );
            assert_eq!(m.memory_page(0x1004).unwrap().byte(0x1004), Some(40));
        }
    }
    let t = Table::parse(include_str!("fixtures/bytes.xml").into()).unwrap();
    let e = t.run_lua_with_image(Some(41), Some(&m)).unwrap_err();
    assert!(e.to_string().contains("requires_simulated_writes"), "{e}");
}

#[test]
fn deactivate_only_does_not_require_or_start_unselected_children() {
    let t = Table::parse(
        r#"<CheatTable><CheatEntries>
<CheatEntry><ID>1</ID><Options moDeactivateChildrenAsWell="1"/>
<AssemblerScript>{$lua}
print('root')</AssemblerScript>
<CheatEntries><CheatEntry><ID>2</ID><AssemblerScript>{$lua}
error('unexpected child')</AssemblerScript></CheatEntry></CheatEntries>
</CheatEntry></CheatEntries></CheatTable>"#
            .into(),
    )
    .unwrap();
    let report = t.run_lua(Some(1)).unwrap();
    assert_eq!(report.output, ["root"]);
    assert!(report.dependencies.is_empty());
}

// Compare successful reports and full failure chains, including the absence
// of partial stdout. Both adapters run in fresh processes on each iteration.
fn compare_frontends(path: &str, mode: &str, args: &[&str], expected: &Outcome) {
    let work = tempfile::tempdir().unwrap();
    let mut commands = vec![Command::new(env!("CARGO_BIN_EXE_cheat-star"))];
    if let Some(binary) = std::env::var_os("CHEAT_STAR_TEST_APPIMAGE") {
        commands.push(packaged(&binary, &work));
    }
    for mut cmd in commands {
        let result = cmd.args([mode, path]).args(args).output().unwrap();
        let err = String::from_utf8(result.stderr).unwrap();
        match expected {
            Ok(report) => {
                assert!(
                    result.status.success() && err.is_empty(),
                    "{path} {args:?} {err}"
                );
                assert_eq!(
                    &serde_json::from_slice::<Value>(&result.stdout).unwrap(),
                    report
                );
            }
            Err(reason) => {
                assert_eq!(result.status.code(), Some(1), "{path} {args:?} {err}");
                assert!(result.stdout.is_empty());
                assert_eq!(err, format!("{path}: {reason}\n"));
            }
        }
    }
}

#[test]
fn explicit_field_transport_has_no_results_on_failed_cleanup() {
    let path = "tests/fixtures/cooperative.xml";
    let t = Table::open(path.as_ref()).unwrap();
    for _ in 0..2 {
        for field in ["score", "reserve"] {
            for (id, ms, ok) in [("8", "2", true), ("9", "2", false), ("8", "0", false)] {
                let result = cooperative::cooperative_tick(
                    &t,
                    id.parse().unwrap(),
                    field.parse().unwrap(),
                    40,
                    ms.parse().unwrap(),
                )
                .map(|r| serde_json::to_value(r).unwrap())
                .map_err(|e| format!("{e:#}"));
                assert_eq!(result.is_ok(), ok);
                if let Ok(ref tick) = result {
                    assert_eq!(tick["after"], 42);
                    assert_eq!(tick["run"]["timers"]["callbacks"], 2);
                }
                let rejected = Command::new(env!("CARGO_BIN_EXE_cheat-star"))
                    .args(["--cooperative", path, id, field, "40", ms])
                    .output()
                    .unwrap();
                assert_eq!(rejected.status.code(), Some(2));
                assert!(!String::from_utf8_lossy(&rejected.stderr).contains("--cooperative"));
            }
        }
    }
}

#[test]
fn record_and_data_families_repeat_with_and_without_permission() {
    use cheat_star::scan::MemoryImage;
    let input = "tests/fixtures/bytes.json";
    let m = MemoryImage::open(input.as_ref()).unwrap();
    for (path, id, count) in [
        ("tests/fixtures/records.xml", "14", 6),
        ("tests/fixtures/layout.xml", "50", 4),
        ("tests/fixtures/layout.xml", "51", 3),
    ] {
        let t = Table::open(path.as_ref()).unwrap();
        let xml = t.to_xml().unwrap();
        let mut first = None;
        for _ in 0..2 {
            let selector = id.parse().unwrap();
            let (run, after) = t.simulate_image(selector, &m, 0).unwrap();
            assert_eq!(run.writes.unwrap().operations, count);
            assert!(run.symbols.is_empty());
            for at in (0x1000..0x1008).chain(0x2000..0x2004) {
                assert_eq!(
                    after.memory_page(at).unwrap().byte(at),
                    m.memory_page(at).unwrap().byte(at)
                );
            }
            if id == "14" {
                assert_eq!(run.output, ["enabled\t42\t42\t84", "disabled\t40\t163"]);
            }
            let report = serde_json::to_value(&run).unwrap();
            assert_eq!(first.get_or_insert_with(|| report.clone()), &report);
            compare_frontends(
                path,
                "--run-lua",
                &[id, "--memory", input, "--simulate-writes"],
                &Ok(report),
            );
            let err = t
                .run_lua_selected(Session {
                    id: Some(selector),
                    image: Some(&m),
                    ..Default::default()
                })
                .unwrap_err();
            compare_frontends(
                path,
                "--run-lua",
                &[id, "--memory", input],
                &Err(format!("{err:#}")),
            );
            assert_eq!(t.to_xml().unwrap(), xml);
        }
    }
}

#[test]
fn local_and_group_permissions_match_after_reopening_and_veto() {
    for _ in 0..2 {
        let path = "tests/fixtures/local-data.xml";
        let t = Table::open(path.as_ref()).unwrap();
        let id = "41@0".parse().unwrap();
        for local in [false, true] {
            let mut args = vec!["41@0"];
            let mut allowed = vec![];
            if local {
                args.extend(["--local-data", "41@0"]);
                allowed.push(id);
            }
            let result = t
                .run_lua_with_local_data(
                    Session {
                        id: Some(id),
                        ..Default::default()
                    },
                    &allowed,
                )
                .map(|r| {
                    assert_eq!(r.output, ["1\t2"]);
                    serde_json::to_value(r).unwrap()
                })
                .map_err(|e| format!("{e:#}"));
            assert_eq!(result.is_ok(), local);
            compare_frontends(path, "--run-lua", &args, &result);
        }
        let dir = tempfile::tempdir().unwrap();
        for ready in [false, true] {
            let mut t = Table::open("tests/fixtures/group.xml".as_ref()).unwrap();
            if ready {
                t.entries[2].description.value = "Ready".into();
            }
            let path = dir.path().join(if ready { "fixed.CT" } else { "veto.CT" });
            t.save_copy(&path).unwrap();
            let t = Table::open(&path).unwrap();
            let result = t
                .run_lua_selected(Session {
                    id: Some("10".parse().unwrap()),
                    allowed: &["11@1".parse().unwrap(), "11@2".parse().unwrap()],
                    ..Default::default()
                })
                .map(|r| serde_json::to_value(r).unwrap())
                .map_err(|e| format!("{e:#}"));
            assert_eq!(result.is_ok(), ready);
            compare_frontends(
                path.to_str().unwrap(),
                "--run-lua",
                &["10", "--allow-record", "11@1", "--allow-record", "11@2"],
                &result,
            );
        }
    }
}

#[test]
fn image_layout_rejects_bad_rows_before_the_initializer() {
    let m = cheat_star::scan::MemoryImage::parse(include_bytes!("fixtures/bytes.json")).unwrap();
    for (row, code) in [
        ("label(Item)\n1000: dd 1", "unplaced_label"),
        ("label(Item)\nlabel(ITEM)", "duplicate_label"),
        ("label(Item)\nItem: dd 1", "label_without_origin"),
        ("1000: dw 10000", "integer_range"),
        ("1004: dq 1", "missing_data_span"),
        ("1004: dd 1\n[DISABLE]\ndd 0", "missing_data_origin"),
        ("1000: dd 1,,2", "invalid_data_row"),
        ("1000: dd 1\n[DISABLE]\n1000: invalid_opcode", "unsupported"),
    ] {
        let t=Table::parse(format!("<CheatTable><LuaScript>error('initializer ran')</LuaScript><CheatEntries><CheatEntry><ID>3</ID><AssemblerScript>[ENABLE]\n{row}</AssemblerScript></CheatEntry></CheatEntries></CheatTable>")).unwrap();
        let err = t.simulate_image(3.into(), &m, 0).err().unwrap().to_string();
        assert!(
            err.contains(code)
                && err.contains("#3@0")
                && err.contains("line")
                && err.contains(if row.contains("DISABLE") {
                    "Disable"
                } else {
                    "Enable"
                }),
            "{err}"
        );
        assert_eq!(m.memory_page(0x1004).unwrap().byte(0x1004), Some(40));
    }
}

#[test]
fn syntax_memory_time_and_event_limits_match_across_frontends() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("limits.CT");
    let file = path.to_str().unwrap();
    for (script, ok) in [
        (
            "local s=string.rep('x',100); assert(#s==100); print('ready')",
            true,
        ),
        ("return string.rep('x',70000000)", false),
        ("while true do end", false),
        ("for i=1,257 do createTimer() end", false),
        (
            "createTimer(1,function() error('timed failure') end)",
            false,
        ),
        ("createTimer(1,function() print('tick') end)", true),
    ] {
        let xml = format!("<CheatTable><LuaScript><![CDATA[{script}]]></LuaScript></CheatTable>");
        std::fs::write(&path, &xml).unwrap();
        let t = Table::open(&path).unwrap();
        for _ in 0..2 {
            let result = t
                .run_lua_for(None, None, &[], 1)
                .map(|r| serde_json::to_value(r).unwrap())
                .map_err(|e| format!("{e:#}"));
            assert_eq!(result.is_ok(), ok, "{script}");
            compare_frontends(file, "--run-lua", &["--advance-ms", "1"], &result);
            assert_eq!(t.to_xml().unwrap(), xml);
        }
    }
}

#[test]
fn hotkey_changes_are_explicit_and_reset_between_runs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keys.CT");
    let file = path.to_str().unwrap();
    std::fs::write(&path,r#"<CheatTable><CheatEntries><CheatEntry><ID>41</ID><VariableType>4 Bytes</VariableType><Address>1004</Address>
<Hotkeys><Hotkey><ID>1</ID><Keys><Key>65</Key></Keys><Action>Increase Value</Action><Value>2</Value></Hotkey></Hotkeys></CheatEntry></CheatEntries>
<LuaScript><![CDATA[assert(readInteger(0x1004)==40)
AddressList[0].Hotkey[0].OnPostHotkey=function() print(readInteger(0x1004)) end]]></LuaScript></CheatTable>"#).unwrap();
    let key = dir.path().join("events.json");
    std::fs::write(
        &key,
        r#"{"keys":[{"at_ms":1,"key":65,"down":true},{"at_ms":2,"key":65,"down":false}]}"#,
    )
    .unwrap();
    let responses = cheat_star::lua::Responses::open(&key).unwrap();
    let t = Table::open(&path).unwrap();
    let input = "tests/fixtures/bytes.json";
    let image = cheat_star::scan::MemoryImage::open(input.as_ref()).unwrap();
    for _ in 0..2 {
        for simulate in [true, false] {
            let mut args = vec![
                "--allow-hotkey",
                "41",
                "--memory",
                input,
                "--advance-ms",
                "2",
                "--responses",
                key.to_str().unwrap(),
            ];
            if simulate {
                args.push("--simulate-writes");
            }
            let result = t
                .run_lua_with_options(Session {
                    hotkeys: &[41],
                    simulate,
                    image: Some(&image),
                    advance_ms: 2,
                    responses: Some(&responses),
                    ..Default::default()
                })
                .map(|r| {
                    assert_eq!(r.output, ["42"]);
                    assert_eq!(r.keyboard.as_ref().unwrap().record_actions, 1);
                    serde_json::to_value(r).unwrap()
                })
                .map_err(|e| format!("{e:#}"));
            assert_eq!(result.is_ok(), simulate, "{result:?}");
            compare_frontends(file, "--run-lua", &args, &result);
        }
    }
}

#[test]
fn matrix_distinguishes_preparation_resolution_and_actual_execution() {
    let input = "tests/fixtures/bytes.json";
    let image = cheat_star::scan::MemoryImage::open(input.as_ref()).unwrap();
    for path in [
        "tests/fixtures/records.xml",
        "tests/fixtures/layout.xml",
        "tests/fixtures/local-data.xml",
    ] {
        let t = Table::open(path.as_ref()).unwrap();
        let matrix = t.compatibility_matrix(Some(&image)).unwrap();
        assert_eq!(matrix["executed"], false);
        for row in matrix["entries"].as_array().unwrap() {
            assert_eq!(row["copy_reopen"], "passed_disk");
            assert_ne!(row["activation"], "passed");
        }
        let rows = &matrix["entries"];
        if path.ends_with("records.xml") {
            assert_eq!(rows[1]["resolution"], "passed");
            assert_eq!(rows[5]["compilation"], "passed");
            assert!(rows[5]["calls"]["image_calls"].as_u64().unwrap() > 0);
        } else if path.ends_with("layout.xml") {
            assert_eq!(rows[0]["image_read"]["status"], "blocked");
            assert_eq!(rows[1]["image_simulation"]["status"], "prepared");
        } else {
            assert_eq!(rows[0]["local_data"]["status"], "prepared");
        }
        compare_frontends(path, "--capabilities", &["--memory", input], &Ok(matrix));
    }
}

#[test]
fn nested_group_veto_restores_only_transitions_owned_by_this_tree() {
    let table = Table::parse(
        r#"<CheatTable><CheatEntries>
<CheatEntry><ID>1</ID><GroupHeader>1</GroupHeader><Options moBindActivation="1"/>
<CheatEntries>
<CheatEntry><ID>2</ID><GroupHeader>1</GroupHeader><Options moActivateChildrenAsWell="1"/>
<CheatEntries>
<CheatEntry><ID>3</ID><AssemblerScript>[ENABLE]
{$lua}
local timer=createTimer(nil,false)
timer.OnTimer=function() error('late') end
timer.Enabled=true
{$asm}
[DISABLE]
{$lua}
released=true
</AssemblerScript></CheatEntry>
</CheatEntries></CheatEntry>
<CheatEntry><ID>4</ID><AssemblerScript>{$lua}
error('veto must prevent execution')
</AssemblerScript></CheatEntry>
</CheatEntries></CheatEntry></CheatEntries>
<LuaScript><![CDATA[
AddressList[3].OnActivate=function() return false end
function onMemRecPostExecute(row,on,ok)
  if row.ID==1 and not ok then
    assert(released and not AddressList[1].Active and not AddressList[2].Active)
    error('verified nested cleanup')
  end
end
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    for _ in 0..2 {
        let error = table
            .run_lua_with_dependencies(Some(1), None, &[2, 3, 4])
            .unwrap_err()
            .to_string();
        assert!(error.contains("verified nested cleanup"), "{error}");
    }
}

#[path = "fixtures/cooperative.rs"]
mod cooperative;
