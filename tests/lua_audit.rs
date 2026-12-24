use cheat_star::{
    Table,
    compat::Phase,
    lua::{ApiReport, Availability::*, GlobalCalls},
};

fn table(init: &str, record: &str) -> Table {
    Table::parse(format!(
        r#"<CheatTable><CheatEntries>
    <CheatEntry><ID>41</ID><AssemblerScript><![CDATA[{record}]]></AssemblerScript></CheatEntry>
    </CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"#
    ))
    .unwrap()
}
fn group<'a>(report: &'a ApiReport, name: &str) -> &'a GlobalCalls {
    report
        .globals
        .iter()
        .find(|g| g.name == name)
        .unwrap_or_else(|| panic!("Missing {name} in {report:?}"))
}
#[test]
fn ignores_strings_comments_methods_locals_and_shadowed_environments() {
    let t = table(
        r#"
-- never()
--[=[alsoNever()]=]
local text=[==[readString()]==]
local function writeInteger(x) return x end
local f=other
local function run(inner)
  inner()
  f()
  writeInteger(1)
  object:open()
  object.member()
  local function nested() return missing(inner(readInteger(123))) end
  do local _ENV=object; shadowed(); local function x() innerShadowed() end end
end
while true do end
"#,
        "",
    );
    let r = t.audit_lua().unwrap();
    assert!(r.syntax.errors.is_empty());
    assert_eq!(r.calls, 2, "{r:?}");
    assert_eq!(group(&r, "readInteger").availability, Memory);
    assert_eq!(group(&r, "missing").availability, Unresolved);
    assert_eq!(group(&r, "missing").examples[0].line, 13);
}
#[test]
fn groups_all_phases_and_separates_table_assignments_from_adapter_functions() {
    let t = table(
        "function helper() return GetAddress('foo') end\nhelper()",
        r#"[ENABLE]
{$lua}
helper()
WriteInteger(1,ReadInteger(2))
unknown()
{$asm}
[DISABLE]
{$lua}
unknown()
ShowMessage('ok')
"#,
    );
    let r = t.audit_lua().unwrap();
    assert_eq!(r.syntax.embedded_chunks, 2);
    assert_eq!(r.calls, 8);
    assert_eq!(r.unresolved_calls, 2);
    assert_eq!(r.globals[0].name, "helper");
    assert_eq!(group(&r, "helper").availability, TableAssigned);
    assert_eq!(group(&r, "helper").examples[0].phase, Phase::Table);
    assert_eq!(group(&r, "GetAddress").availability, Offline);
    assert_eq!(group(&r, "ReadInteger").availability, Memory);
    assert_eq!(group(&r, "WriteInteger").availability, Simulation);
    assert_eq!(group(&r, "ShowMessage").availability, Offline);
    let sites = &group(&r, "unknown").examples;
    assert_eq!(sites[0].entry, Some(0));
    assert_eq!(sites[0].id.as_deref(), Some("41"));
    assert_eq!((sites[0].phase, sites[0].line), (Phase::Enable, 5));
    assert_eq!((sites[1].phase, sites[1].line), (Phase::Disable, 9));
}
#[test]
fn diagnostics_retain_valid_chunks_without_executing_them() {
    let t = table(
        "error('do not run')",
        "[ENABLE]\n{$lua}\nlocal = broken\n[DISABLE]\n{$lua}\nlast()",
    );
    let r = t.audit_lua().unwrap();
    assert_eq!(
        serde_json::to_value(&r.syntax).unwrap(),
        serde_json::to_value(t.check_lua().unwrap()).unwrap()
    );
    assert_eq!(r.syntax.errors[0].line, Some(3));
    assert_eq!(r.unresolved_calls, 1);
    assert_eq!(group(&r, "last").examples[0].line, 6);
}
#[test]
fn handles_large_constant_tables_binary_strings_and_bounded_examples() {
    let mut init = String::from("local t={'\\255',1,3.14159,");
    for i in 0..400 {
        init.push_str(&format!("'{i}',"))
    }
    init.push_str(&format!("'{}'}}\n", "x".repeat(512)));
    init.push_str("function userFn() end\nuserFn()\n");
    init.push_str(&"afterConstants()\n".repeat(50));
    let r = table(&init, "").audit_lua().unwrap();
    assert_eq!(r.calls, 51);
    assert_eq!(group(&r, "userFn").availability, TableAssigned);
    assert_eq!(r.unresolved_calls, 50);
    assert_eq!(r.globals[0].examples.len(), 5);
}
#[test]
fn api_report_is_available_on_the_cli_even_with_parse_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("audit.CT");
    for (script, status) in [("unknown()", 0), ("local =", 1)] {
        std::fs::write(&path, table(script, "").to_xml().unwrap()).unwrap();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_cheat-star"))
            .arg("--audit-lua")
            .arg(&path)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(status));
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["unresolved_calls"], 1 - status);
    }
}

#[test]
fn batch_keeps_helper_scope_local_and_counts_each_affected_table_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.arg("--audit-lua");
    for (name, init) in [
        ("one", "function h() end h() x()"),
        ("two", "h() h() x()"),
        ("bad", "local ="),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, table(init, "").to_xml().unwrap()).unwrap();
        cmd.arg(path);
    }
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let r: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(r["calls"], 5);
    assert_eq!(r["errors"], 1);
    assert_eq!(r["unresolved_calls"], 4);
    assert_eq!(r["unresolved"][0]["name"], "x");
    assert_eq!(r["unresolved"][0]["tables"], 2);
    assert_eq!(r["unresolved"][1]["tables"], 1);
    assert_eq!(r["unresolved"][1]["first_table"], 1);
}
