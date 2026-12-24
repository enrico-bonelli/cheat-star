//! Synthetic XML only. The runtime must reject the first unsupported line
//! before calling even the initializer. The AA inventory remains independent.
use cheat_star::{
    Table,
    compat::Phase,
    lua::{AaBlocker, RecordSelector, Session},
};

fn owner(id: u32, script: &str, count: usize) -> String {
    let keys = (0..count).map(|i|format!(r#"<Hotkey><ID>{i}</ID><Keys><Key>{}</Key></Keys><Action>Activate</Action></Hotkey>"#,65+i)).collect::<String>();
    format!(
        "<CheatEntry><ID>{id}</ID><Hotkeys>{keys}</Hotkeys><AssemblerScript><![CDATA[{script}]]></AssemblerScript></CheatEntry>"
    )
}

fn fixture(entries: &str) -> Table {
    Table::parse(format!("<CheatTable><CheatEntries>{entries}</CheatEntries><LuaScript>error('initializer ran')</LuaScript></CheatTable>")).unwrap()
}

fn run_error(t: &Table, selector: &str) -> anyhow::Error {
    let selection: RecordSelector = selector.parse().unwrap();
    let err = t
        .run_lua_selected(Session {
            hotkeys: &[selection],
            ..Session::default()
        })
        .unwrap_err();
    assert!(!err.to_string().contains("initializer ran"), "{err}");
    err
}

#[test]
fn assembly_only_reports_first_operation_and_omits_operands() {
    let script =
        "[ENABLE]\n// a comment\nAoBScanModule(Example,fictional.bin,01 02 ??)\nalloc(Sample,8)";
    let t = fixture(&owner(41, script, 1));
    let before = t.to_xml().unwrap();
    let report = t.check_hotkeys().unwrap();
    assert_eq!(report.prepared, 0);
    assert_eq!(report.aa_blockers["aobscanmodule"], 1);
    assert_eq!(report.aa_blockers.len(), 1);
    let b = report.owners[0].aa_blocker.as_ref().unwrap();
    assert_eq!(b.lua_blocks, 0);
    assert_eq!(b.finding.phase, Phase::Enable);
    assert_eq!(b.finding.line, 3);
    assert_eq!(b.finding.code, "unsupported");
    let err = run_error(&t, "41@0");
    assert_eq!(err.to_string(), *report.owners[0].error.as_ref().unwrap());
    assert!(err.to_string().contains("no Lua block"));
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains("fictional.bin") && !json.contains("01 02"));
    assert_eq!(before, t.to_xml().unwrap());
}

#[test]
fn mixed_record_keeps_lua_strings_and_comments_out_of_the_diagnostic() {
    let script = r#"define(BaseValue,#10)
[ENABLE]
{$lua}
local text = [=[alloc(inside,8)
aobscanmodule(inside)]=]
error("block ran")
{$asm}
{alloc(comment,8)}
assert(BaseValue,??)
  ALLOC (Sample,8)
[DISABLE]
dealloc(Sample)"#;
    let t = fixture(&owner(42, script, 1));
    let err = run_error(&t, "42@0");
    let blocker = err.downcast_ref::<AaBlocker>().unwrap();
    assert_eq!(blocker.lua_blocks, 1);
    assert_eq!(blocker.selector, "42@0");
    assert_eq!(blocker.finding.line, 10);
    assert_eq!(blocker.finding.operation, "alloc");
    assert!(!err.to_string().contains("block ran"));
    let report = t.check_hotkeys().unwrap();
    let json = serde_json::to_value(report).unwrap();
    assert_eq!(
        json["owners"][0]["aa_blocker"],
        serde_json::json!({
            "selector":"42@0","lua_blocks":1,"operation":"alloc",
            "code":"unsupported","phase":"Enable","line":10
        })
    );
}

#[test]
fn counts_are_per_binding_even_for_duplicate_ids() {
    let a = owner(7, "[ENABLE]\nalloc(Example,8)\nlabel(Later)", 2);
    let b = owner(
        7,
        "[ENABLE]\n{$lua}\nprint(1)\n{$asm}\n[DISABLE]\n  dealloc(Example)",
        1,
    );
    let good = owner(8, "[ENABLE]\n{$lua}\nerror('not executed')", 1);
    let t = fixture(&(a + &b + &good));
    let report = t.check_hotkeys().unwrap();
    assert_eq!(
        (report.prepared, report.bindings, report.ambiguous_bindings),
        (1, 4, 3)
    );
    assert_eq!(report.aa_blockers["alloc"], 2);
    assert_eq!(report.aa_blockers["dealloc"], 1);
    let blocker = report.owners[1].aa_blocker.as_ref().unwrap();
    assert_eq!(blocker.finding.phase, Phase::Disable);
    assert_eq!(blocker.finding.line, 6);
    assert_eq!(blocker.selector, "7@1");
    assert_eq!(
        run_error(&t, "7@1").to_string(),
        *report.owners[1].error.as_ref().unwrap()
    );
    assert!(report.owners[2].aa_blocker.is_none());
}

#[test]
fn invalid_supported_directives_have_their_own_codes() {
    for (line, op, code) in [
        ("define(X,X)", "define", "invalid_define_expression"),
        ("assert(1000,ZZ)", "assert", "invalid_pattern"),
        ("assert(1000,00,11)", "assert", "bad_assert"),
        ("db 00", "db", "unsupported"),
        ("Data: dd 0", "origin", "unsupported"),
    ] {
        let t = fixture(&owner(
            9,
            &format!("// prefix\r\n{line}\r\n[ENABLE]\r\nalloc(Later,8)"),
            1,
        ));
        let report = t.check_hotkeys().unwrap();
        let b = &report.owners[0].aa_blocker.as_ref().unwrap().finding;
        assert_eq!(
            (b.phase, b.line, b.operation.as_str(), b.code),
            (Phase::Shared, 2, op, code),
            "{line}"
        );
    }
}

#[test]
fn non_aa_failures_and_incomplete_source_do_not_invent_directives() {
    let a = owner(1, "[ENABLE]\n{$lua}\nlocal =", 1);
    let b = owner(2, "[ENABLE]\ndefine(Name,#10)", 1);
    let c = owner(3, "[ENABLE]\n{unterminated", 1);
    let report = fixture(&(a + &b + &c)).check_hotkeys().unwrap();
    assert_eq!(report.prepared, 0);
    assert!(report.aa_blockers.is_empty());
    assert!(
        report
            .owners
            .iter()
            .all(|o| o.error.is_some() && o.aa_blocker.is_none())
    );
}

#[test]
fn bounded_operation_names_and_all_three_phases() {
    let op = "x".repeat(5000);
    let t = fixture(&owner(42, &format!("[ENABLE]\n{op}(private)"), 1));
    let report = t.check_hotkeys().unwrap();
    assert_eq!(report.aa_blockers["other"], 1);
    assert!(!report.owners[0].error.as_ref().unwrap().contains(&op));
    let t = fixture(&owner(
        42,
        "[ENABLE]\n{$lua}\nprint('ok')\n{$asm}\n[DISABLE]\nalloc(Late,8)",
        1,
    ));
    let err = t.run_lua(Some(42)).unwrap_err();
    assert!(err.to_string().contains("Disable line 6"));
    assert!(err.to_string().contains("alloc"));
}
