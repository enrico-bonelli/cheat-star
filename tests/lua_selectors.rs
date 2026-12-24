use cheat_star::{
    Table,
    lua::{RecordSelector, Session},
    scan::MemoryImage,
};
use std::process::Command;

fn parse(s: &str) -> RecordSelector {
    s.parse().unwrap()
}

fn fixture(init: &str) -> Table {
    let owner = |name: &str| {
        format!(
            r#"<CheatEntry><ID>41</ID><Description>"{name}"</Description>
<Hotkeys><Hotkey><ID>0</ID><Action>Activate</Action><Keys><Key>112</Key></Keys></Hotkey></Hotkeys>
<AssemblerScript><![CDATA[[ENABLE]
{{$lua}}
print('on',memrec.Description)
[DISABLE]
{{$lua}}
print('off',memrec.Description)
]]></AssemblerScript></CheatEntry>"#
        )
    };
    Table::parse(format!(
        r#"<CheatTable><CheatEntries>
<CheatEntry><ID>9</ID><Description>"Group"</Description><GroupHeader>1</GroupHeader>
<CheatEntries>{}</CheatEntries></CheatEntry>{}
</CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"#,
        owner("A"),
        owner("B")
    ))
    .unwrap()
}

#[test]
fn syntax_and_bounds_are_checked_before_user_lua() {
    for bad in [
        "",
        "@",
        "@1",
        "2@",
        "-1",
        "1@-1",
        "1@+2",
        "3@4@1",
        "0x20@0",
        "4294967296",
        "2@99999999999999999999999",
    ] {
        assert!(bad.parse::<RecordSelector>().is_err(), "{bad}");
    }
    assert_eq!(
        parse("0@0"),
        RecordSelector {
            id: 0,
            entry: Some(0)
        }
    );
    let t = fixture("error('unexpected initializer')");
    for (selector, error) in [
        ("41", "Ambiguous record ID 41"),
        ("41@0", "does not match"),
        ("9@1", "does not match"),
        ("41@3", "does not match"),
    ] {
        let err = t
            .run_lua_selected(Session {
                id: Some(parse(selector)),
                ..Session::default()
            })
            .unwrap_err()
            .to_string();
        assert!(err.contains(error) && !err.contains("initializer"), "{err}");
    }
    let err = t.run_lua(Some(41)).unwrap_err().to_string();
    assert!(err.contains("41@1") && err.contains("41@2"), "{err}");
}

#[test]
fn qualified_root_and_hotkey_can_share_id_without_sharing_authorization() {
    let t = fixture(
        r#"
assert(getMemoryRecordByID(41)==nil)
assert(not pcall(function() AddressList[1].Active=true end))
assert(not pcall(function() AddressList[2].Active=true end))
createTimer(1,function() keyDown(VK_F1) end)
"#,
    );
    let r = t
        .run_lua_selected(Session {
            id: Some(parse("41@1")),
            hotkeys: &[parse("41@2")],
            advance_ms: 1,
            ..Session::default()
        })
        .unwrap();
    assert_eq!(r.output, ["on\tA", "on\tB", "off\tA", "off\tB"]);
    assert_eq!(r.dependencies.len(), 2);
    assert!(
        r.dependencies
            .iter()
            .all(|d| d.record_id == 41 && d.record_entry == Some(2))
    );
    assert!(r.dependencies[1].cleanup);
}

#[test]
fn dependency_uses_original_entry_after_reordering_and_restores_caller() {
    let t = fixture("assert(getMemoryRecordByID(41)==nil)");
    let xml = t.to_xml().unwrap().replacen(
        "print('on',memrec.Description)",
        r#"
local child=AddressList[2]
memrec.Parent=nil
assert(memrec.Index==2 and child.Index==1)
child.Active=true
assert(memrec.Description=='A')
print('parent')"#,
        1,
    );
    let t = Table::parse(xml).unwrap();
    let r = t
        .run_lua_selected(Session {
            id: Some(parse("41@1")),
            allowed: &[parse("41@2")],
            ..Session::default()
        })
        .unwrap();
    assert_eq!(r.output, ["on\tB", "parent", "off\tA", "off\tB"]);
    assert_eq!(r.dependencies[0].caller_entry, Some(1));
    assert_eq!(r.dependencies[0].record_entry, Some(2));
    assert_eq!(r.dependencies[0].caller_id, Some(41));
    assert_eq!(r.dependencies[1].caller_entry, None);
}

#[test]
fn all_qualified_hotkeys_follow_document_order_and_do_not_renumber_xml() {
    let t = fixture("keyDown(112)");
    let xml = t.to_xml().unwrap();
    let run = t
        .run_lua_selected(Session {
            hotkeys: &[parse("41@2"), parse("41@1")],
            ..Session::default()
        })
        .unwrap();
    assert_eq!(run.output, ["on\tA", "on\tB", "off\tB", "off\tA"]);
    assert_eq!(run.keyboard.unwrap().record_actions, 2);
    assert_eq!(t.to_xml().unwrap(), xml);
    let err = t
        .run_lua_selected(Session {
            id: Some(parse("41@1")),
            hotkeys: &[parse("41@1")],
            ..Session::default()
        })
        .unwrap_err()
        .to_string();
    assert!(err.contains("root record"));
}

#[test]
fn bare_and_qualified_references_to_the_same_slot_conflict() {
    let t = fixture("error('unexpected initializer')");
    let xml = t
        .to_xml()
        .unwrap()
        .replacen("<ID>41</ID>", "<ID>17</ID>", 1);
    let t = Table::parse(xml).unwrap();
    let err = t
        .run_lua_selected(Session {
            hotkeys: &[parse("17@1"), parse("17")],
            ..Session::default()
        })
        .unwrap_err()
        .to_string();
    assert!(err.contains("Duplicate hotkey"), "{err}");
    let err = t
        .run_lua_selected(Session {
            id: Some(parse("41")),
            allowed: &[parse("41@2")],
            ..Session::default()
        })
        .unwrap_err()
        .to_string();
    assert!(err.contains("Duplicate requested"), "{err}");
}

#[test]
fn inventory_compiles_only_and_reports_owner_and_initializer_errors() {
    let t = fixture("error('do not run')");
    let check = t.check_hotkeys().unwrap();
    assert_eq!(
        (check.bindings, check.prepared, check.ambiguous_bindings),
        (2, 2, 2)
    );
    assert_eq!(check.owners[0].selector.as_deref(), Some("41@1"));
    assert_eq!(check.owners[1].description, "B");
    let broken = t
        .to_xml()
        .unwrap()
        .replacen("print('on',memrec.Description)", "local =", 1);
    let check = Table::parse(broken).unwrap().check_hotkeys().unwrap();
    assert_eq!(check.prepared, 1);
    assert!(check.owners[0].error.as_ref().unwrap().contains("Enable"));
    let bad = fixture("local =").check_hotkeys().unwrap();
    assert!(bad.initializer_error.is_some());
    assert_eq!(bad.prepared, 0);
}

#[test]
fn duplicate_value_bindings_remain_scoped_to_the_selected_memory_copy() {
    let body = |v: u8| {
        format!(
            "<CheatEntry><ID>5</ID><VariableType>Byte</VariableType><Address>1100</Address><Hotkeys><Hotkey><Action>Set Value</Action><Keys><Key>65</Key></Keys><Value>{v}</Value></Hotkey></Hotkeys></CheatEntry>"
        )
    };
    let t=Table::parse(format!("<CheatTable><CheatEntries>{}{}</CheatEntries><LuaScript>keyDown(65) print(AddressList[0].Value)</LuaScript></CheatTable>",body(10),body(20))).unwrap();
    let check = t.check_hotkeys().unwrap();
    assert!(
        check
            .owners
            .iter()
            .all(|o| o.requires_memory && o.requires_simulation)
    );
    let image = MemoryImage::parse(include_bytes!("../examples/tour.json")).unwrap();
    for (selector, expected) in [("5@0", "10"), ("5@1", "20")] {
        let run = t
            .run_lua_selected(Session {
                hotkeys: &[parse(selector)],
                image: Some(&image),
                simulate: true,
                ..Session::default()
            })
            .unwrap();
        assert_eq!(run.output, [expected]);
        assert_eq!(run.writes.unwrap().operations, 1);
    }
}

#[test]
fn cli_reports_qualified_selectors_and_rejects_malformed_input() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("two.CT");
    std::fs::write(&file, fixture("keyDown(112)").to_xml().unwrap()).unwrap();
    let cli = |cmd: &str, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cheat-star"))
            .arg(cmd)
            .arg(&file)
            .args(args)
            .output()
            .unwrap()
    };
    let check = cli("--check-hotkeys", &[]);
    let report: serde_json::Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(report["owners"][1]["selector"], "41@2");
    let r = cli("--run-lua", &["--allow-hotkey", "41@2"]);
    let run: serde_json::Value = serde_json::from_slice(&r.stdout).unwrap();
    assert_eq!(run["output"][0], "on\tB");
    assert_eq!(run["dependencies"][0]["record_entry"], 2);
    assert_eq!(
        cli("--run-lua", &["--allow-hotkey", "41"]).status.code(),
        Some(1)
    );
    assert_eq!(cli("--run-lua", &["41@?"]).status.code(), Some(2));
}
