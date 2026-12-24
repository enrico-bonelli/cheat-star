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
            let mut command = Command::new(path);
            command.arg("--appimage-extract-and-run");
            assert_eq!(cli(command, ms), expected, "AppImage at {ms} ms");
        }
    }
}
