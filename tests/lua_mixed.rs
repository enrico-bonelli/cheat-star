//! All inputs are synthetic. Inventory must never invoke user Lua.
use cheat_star::{
    Table,
    compat::Phase,
    lua::{AaBlocker, Preflight, Session},
};
use serde_json::{Value, json};
use std::process::Command;

fn fixture(init: &str, scripts: &[(&str, &str)]) -> String {
    let entries = scripts.iter().map(|(id, body)| format!(
        "<CheatEntry><ID>{id}</ID><AssemblerScript><![CDATA[{body}]]></AssemblerScript></CheatEntry>"
    )).collect::<String>();
    format!(
        "<CheatTable><CheatEntries>{entries}</CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"
    )
}

const ALLOC: &str =
    "[ENABLE]\nalloc(temporary,16)\nopaqueOp hidden_operand\n{$lua}\nerror('unexpected block')";
const ORIGIN: &str =
    "[ENABLE]\n{$lua}\nprint('never')\n{$asm}\n[DISABLE]\nprivateLabel:\nunknown(123)";
const OK: &str = "define(Sample,#1)\n{$lua}\nerror('unexpected block')";

#[test]
fn separate_first_findings_agree_with_actual_plan_on_duplicate_ids() {
    let t = Table::parse(fixture(
        "error('unexpected initializer')",
        &[("41", ALLOC), ("41", ORIGIN)],
    ))
    .unwrap();
    let before = t.to_xml().unwrap();
    let report = t.check_mixed().unwrap();
    assert_eq!(
        (
            report.partial_records,
            report.prepared_records,
            report.records.len()
        ),
        (2, 0, 2)
    );
    for (index, (phase, op, line, opaque)) in [
        (Phase::Enable, "alloc", 2, "opaqueop"),
        (Phase::Disable, "origin", 6, "unknown"),
    ]
    .into_iter()
    .enumerate()
    {
        let r = &report.records[index];
        assert_eq!(r.entry, index);
        let selector = format!("41@{index}");
        assert_eq!(r.selector.as_ref(), Some(&selector));
        let f = r.static_finding.as_ref().unwrap();
        assert_eq!(
            (f.phase, f.line, f.operation.as_str()),
            (phase, line + 1, opaque)
        );
        let Preflight::AaRejected { finding } = &r.preflight else {
            panic!("{r:?}")
        };
        assert_eq!(
            (finding.phase, finding.line, finding.operation.as_str()),
            (phase, line, op)
        );
        let err = t
            .run_lua_selected(Session {
                id: Some(selector.parse().unwrap()),
                ..Session::default()
            })
            .unwrap_err();
        let actual = err.downcast_ref::<AaBlocker>().unwrap();
        assert_eq!(actual.selector, selector);
        assert_eq!(json!(actual.finding), json!(finding));
    }
    let raw = serde_json::to_string(&report).unwrap();
    for hidden in ["hidden_operand", "temporary", "privateLabel", "unexpected"] {
        assert!(!raw.contains(hidden), "{raw}");
    }
    assert_eq!(before, t.to_xml().unwrap());
}

#[test]
fn static_coverage_does_not_imply_runtime_support() {
    let t = Table::parse(fixture(
        "error('must not run')",
        &[
            ("9", "{$lua}\nprint('pure Lua')"),
            ("8", "alloc(alone,8)"),
            ("7", "alloc(bank,4)\n{$lua}\nerror('blocked')"),
            ("6", OK),
            ("5", "assert(1100,00 ??)\n{$lua}\nerror('requires image')"),
        ],
    ))
    .unwrap();
    let r = t.check_mixed().unwrap();
    assert_eq!(
        (r.records.len(), r.partial_records, r.prepared_records),
        (3, 0, 2)
    );
    assert_eq!(r.records[0].entry, 2);
    assert!(r.records.iter().all(|row| row.static_finding.is_none()));
    assert!(matches!(
        r.records[0].preflight,
        Preflight::AaRejected { .. }
    ));
    assert!(matches!(
        r.records[1].preflight,
        Preflight::Prepared {
            requires_memory: false
        }
    ));
    assert!(matches!(
        r.records[2].preflight,
        Preflight::Prepared {
            requires_memory: true
        }
    ));
    assert!(r.initializer_error.is_none());
}

#[test]
fn initializer_and_embedded_compilation_errors_are_independent() {
    let t = Table::parse(fixture(
        "local =",
        &[
            ("5", OK),
            (
                "6",
                "define(Sample,#1)\n[DISABLE]\n{$lua}\nprint(1)\nlocal =",
            ),
            ("7", ALLOC),
        ],
    ))
    .unwrap();
    let r = t.check_mixed().unwrap();
    let init = r.initializer_error.unwrap();
    assert_eq!(
        (init.phase, init.line, init.code),
        (Phase::Table, 1, "syntax_error")
    );
    assert_eq!(r.prepared_records, 1);
    let Preflight::LuaError { finding } = &r.records[1].preflight else {
        panic!()
    };
    assert_eq!(
        (finding.phase, finding.line, finding.code),
        (Phase::Disable, 5, "syntax_error")
    );
    assert!(matches!(
        r.records[2].preflight,
        Preflight::AaRejected { .. }
    ));
}

#[test]
fn invalid_id_does_not_shift_slots_or_hide_static_diagnostics() {
    let t = Table::parse(fixture("", &[("invalid", ALLOC), ("9", OK)])).unwrap();
    let r = t.check_mixed().unwrap();
    assert!(matches!(r.records[0].preflight, Preflight::InvalidId));
    assert_eq!(r.records[0].selector, None);
    assert_eq!(r.records[0].static_finding.as_ref().unwrap().line, 3);
    assert_eq!(r.records[1].selector.as_deref(), Some("9@1"));
}

#[test]
fn late_bounds_check_can_precede_every_retained_finding() {
    let source = format!(
        "alloc(pool,4)\nreadmem(pool-1,2)\n{}invalid(1)\nassert(0,00)\n{{$lua}}\nprint(1)",
        "opaque x\n".repeat(20)
    );
    let t = Table::parse(fixture("", &[("2", &source)])).unwrap();
    let aa = t.check_aa().unwrap();
    assert_eq!(aa.records[0].findings.len(), 16);
    assert!(aa.records[0].findings.iter().all(|f| f.line > 2));
    let r = t.check_mixed().unwrap();
    let f = r.records[0].static_finding.as_ref().unwrap();
    assert_eq!(
        (f.phase, f.line, f.code),
        (Phase::Shared, 2, "source_out_of_bounds")
    );
}

#[test]
fn comments_and_lua_strings_do_not_create_false_blockers() {
    let script = r#"// alloc(ignored,8)
define(Sample,#10)
{$lua}
local text=[=[
{$asm}
ignored:
]=]
error(text)
{$asm}
[DISABLE]
registersymbol(Sample)"#;
    let t = Table::parse(fixture("", &[("8", &script.replace('\n', "\r\n"))])).unwrap();
    let r = t.check_mixed().unwrap();
    let Preflight::AaRejected { finding } = &r.records[0].preflight else {
        panic!()
    };
    assert_eq!(
        (finding.phase, finding.line, finding.operation.as_str()),
        (Phase::Disable, 11, "registersymbol")
    );
}

#[test]
fn cli_reports_blockers_without_executing_or_modifying_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("mixed table.CT");
    let source = fixture("error('initializer')", &[("1", OK), ("2", ALLOC)]);
    std::fs::write(&file, &source).unwrap();
    let expected = Table::parse(source.clone()).unwrap().check_mixed().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_cheat-star"))
        .arg("--check-mixed")
        .arg(&file)
        .output()
        .unwrap();
    assert!(result.status.success(), "{:?}", result.stderr);
    assert!(result.stderr.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&result.stdout).unwrap(),
        json!(expected)
    );
    assert_eq!(std::fs::read_to_string(file).unwrap(), source);
}

#[test]
fn ambiguous_hex_alias_is_rejected_before_lua_compilation() {
    let t = Table::parse(fixture("", &[("11", "define(A,#10)\n{$lua}\nlocal =")])).unwrap();
    let r = t.check_mixed().unwrap();
    let Preflight::AaRejected { finding } = &r.records[0].preflight else {
        panic!("{r:?}")
    };
    assert_eq!(
        (finding.line, finding.code, finding.operation.as_str()),
        (1, "bad_define", "define")
    );
    assert_eq!(
        r.records[0].static_finding.as_ref().unwrap().code,
        "bad_define"
    );
}

const LOCAL: &str = r#"[ENABLE]
alloc(PrivateBuffer,8)
registersymbol(PrivateBuffer)
PrivateBuffer: dd #12345678
{$lua}
error('unexpected local activation')
{$asm}
[DISABLE]
{$lua}
error('unexpected local cleanup')
{$asm}
unregistersymbol(*)
dealloc(*)"#;

#[test]
fn local_preflight_preserves_strict_report_and_does_not_execute() {
    let t = Table::parse(fixture(
        "error('unexpected initializer')",
        &[("41", OK), ("41", LOCAL), ("41", ALLOC), ("41", ORIGIN)],
    ))
    .unwrap();
    let before = t.to_xml().unwrap();
    let strict = json!(t.check_mixed().unwrap());
    assert!(strict.get("local_prepared_records").is_none());
    let mut extra = json!(t.check_mixed_with_local_data().unwrap());
    assert_eq!(extra["prepared_records"], 1);
    assert_eq!(extra["local_prepared_records"], 1);
    assert_eq!(extra["records"][1]["selector"], "41@1");
    assert_eq!(
        extra["records"][1]["preflight"]["finding"]["operation"],
        "alloc"
    );
    assert_eq!(
        extra["records"][1]["local_preflight"],
        json!({"status":"prepared","requires_memory":false})
    );
    for secret in ["PrivateBuffer", "12345678", "unexpected local"] {
        assert!(!extra.to_string().contains(secret));
    }
    extra
        .as_object_mut()
        .unwrap()
        .remove("local_prepared_records");
    for (i, row) in extra["records"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        assert_eq!(
            row.as_object_mut().unwrap().remove("local_api").is_some(),
            i == 1
        );
        assert_eq!(
            row.as_object_mut()
                .unwrap()
                .remove("local_preflight")
                .is_some(),
            i == 1
        );
    }
    assert_eq!(strict, extra);
    assert_eq!(before, t.to_xml().unwrap());
}

#[test]
fn local_disable_syntax_error_and_broken_initializer_are_reported_separately() {
    let broken = LOCAL.replace("error('unexpected local cleanup')", "local =");
    let t = Table::parse(fixture("local =", &[("5", &broken), ("5", LOCAL)])).unwrap();
    let result = t.check_mixed_with_local_data().unwrap();
    assert_eq!(result.initializer_error.unwrap().phase, Phase::Table);
    assert_eq!(result.local_prepared_records, Some(1));
    let Some(Preflight::LuaError { finding }) = &result.records[0].local_preflight else {
        panic!()
    };
    assert_eq!(
        (finding.phase, finding.line, finding.code),
        (Phase::Disable, 10, "syntax_error")
    );
    assert!(matches!(
        result.records[1].local_preflight,
        Some(Preflight::Prepared {
            requires_memory: false
        })
    ));
    assert!(
        result
            .records
            .iter()
            .all(|r| matches!(r.preflight, Preflight::AaRejected { .. }))
    );
}

#[test]
fn rejected_models_and_invalid_ids_are_never_counted_as_local_attempts() {
    let overlap = LOCAL
        .replace("dd #12345678", "dd 1\nPrivateBuffer+2: db 2")
        .replace("error('unexpected local activation')", "local =");
    let t = Table::parse(fixture(
        "",
        &[("1", &overlap), ("2", ALLOC), ("bad", LOCAL)],
    ))
    .unwrap();
    let r = json!(t.check_mixed_with_local_data().unwrap());
    assert_eq!(r["local_prepared_records"], 0);
    assert_eq!(
        r["records"][0]["local_model"],
        json!({"status":"rejected","line":5,"code":"overlapping_data"})
    );
    assert_eq!(r["records"][1]["allocation_review"]["class"], "opaque");
    assert_eq!(r["records"][2]["preflight"]["status"], "invalid_id");
    assert!(
        r["records"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row.get("local_preflight").is_none())
    );
}

#[test]
fn each_local_root_has_its_own_budget_and_can_be_rechecked() {
    let large = LOCAL.replace("PrivateBuffer,8", "PrivateBuffer,1048576");
    let t = Table::parse(fixture("", &[("7", large.as_str()); 33])).unwrap();
    let report = t.check_mixed_with_local_data().unwrap();
    assert_eq!(report.local_prepared_records, Some(33));
    assert_eq!(report.records[32].selector.as_deref(), Some("7@32"));
    assert_eq!(
        json!(report),
        json!(t.check_mixed_with_local_data().unwrap())
    );
}

#[test]
fn zero_filled_declarations_and_data_are_checked_independently() {
    let declaration = LOCAL.replace("PrivateBuffer: dd #12345678", "");
    let wrong = LOCAL.replace("error('unexpected local activation')", "if then");
    let t = Table::parse(fixture(
        "error('unexpected initializer')",
        &[("8", &declaration), ("9", &wrong)],
    ))
    .unwrap();
    let r = json!(t.check_mixed_with_local_data().unwrap());
    assert_eq!(
        r["records"][0]["allocation_review"]["class"],
        "declarations"
    );
    assert_eq!(r["records"][0]["local_preflight"]["status"], "prepared");
    let failed = &r["records"][1]["local_preflight"];
    assert_eq!(failed["status"], "lua_error");
    assert_eq!(failed["finding"]["line"], 6);
    assert_eq!(r["local_prepared_records"], 1);
}

#[test]
fn local_check_cli_is_compile_only_and_rejects_runtime_flags() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("synthetic sample.CT");
    let source = fixture("error('never run')", &[("41", LOCAL)]);
    std::fs::write(&file, &source).unwrap();
    let command = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cheat-star"))
            .arg("--check-mixed")
            .arg(&file)
            .args(args)
            .output()
            .unwrap()
    };
    let result = command(&["--local-data"]);
    assert!(result.status.success() && result.stderr.is_empty());
    let expected = Table::parse(source.clone())
        .unwrap()
        .check_mixed_with_local_data()
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&result.stdout).unwrap(),
        json!(expected)
    );
    for args in [
        &["--local-data", "41"][..],
        &["--local-data", "--local-data"],
        &["--simulate-writes"],
        &["--memory", "missing.json"],
    ] {
        let error = command(args);
        assert_eq!(error.status.code(), Some(2));
        assert!(error.stdout.is_empty());
    }
    assert_eq!(std::fs::read_to_string(file).unwrap(), source);
}
