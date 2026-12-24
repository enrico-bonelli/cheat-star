//! Exercise only synthetic XML. No target, image, or external script is needed.
use cheat_star::{
    Table,
    lua::{AaBlocker, RecordSelector, Session},
};
use std::{io::Write, process::Command};

fn xml(scripts: &[&str], init: &str) -> String {
    let rows=scripts.iter().map(|body|format!(
        "<CheatEntry><ID>41</ID><AssemblerScript><![CDATA[{body}]]></AssemblerScript></CheatEntry>"
    )).collect::<String>();
    format!(
        "<CheatTable><CheatEntries>{rows}</CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"
    )
}

fn data(value: u8, enable: &str, disable: &str) -> String {
    format!(
        "[ENABLE]\nalloc(Pool,16)\nregistersymbol(Pool)\nPool: dd #{value}\n{{$lua}}\n{enable}\n{{$asm}}\n[DISABLE]\n{{$lua}}\n{disable}\n{{$asm}}\nunregistersymbol(*)\ndealloc(*)"
    )
}

fn id(index: usize) -> RecordSelector {
    RecordSelector {
        id: 41,
        entry: Some(index),
    }
}

fn run(scripts: &[&str], init: &str, local: &[RecordSelector]) -> Vec<String> {
    let t = Table::parse(xml(scripts, init)).unwrap();
    let allowed: Vec<_> = (1..scripts.len()).map(id).collect();
    let before = t.to_xml().unwrap();
    let result = t
        .run_lua_with_local_data(
            Session {
                id: Some(id(0)),
                allowed: &allowed,
                advance_ms: 3,
                ..Default::default()
            },
            local,
        )
        .unwrap();
    assert_eq!(before, t.to_xml().unwrap());
    result.output
}

#[test]
fn scalars_and_labels_are_read_only_and_little_endian() {
    let body = r#"[ENABLE]
alloc(Pool,32)
label(Item)
label(Private)
registersymbol(Pool Item)
Pool: db FF,80
Item: dw FFFE
Private: dd (float)1.5
dq (double)-2.25,FFFFFFFFFFFFFFFF
{$lua}
assert(readByte('pool')==255 and readShortInteger('Pool+1',true)==-128)
assert(readSmallInteger('iTeM',true)==-2 and readSmallInteger('Pool + 2')==65534)
assert(readFloat('Pool+4')==1.5 and readDouble('Item+6')==-2.25)
assert(readQword('Pool+10')==-1 and readQword('Pool+#16')==-1)
local a,b,c=readBytes('POOL',3)
assert(a==255 and b==128 and c==254 and readBytes('item',2,true)[2]==255)
assert(readByte('Private')==nil and getAddressSafe('Pool')==nil)
assert(writeInteger==nil and writeBytes==nil and readPointer==nil and readString==nil)
assert(enumModules==nil and targetIs64Bit==nil)
print(readInteger('Pool+18'))
{$asm}
[DISABLE]
unregistersymbol(*)
dealloc(*)"#;
    assert_eq!(run(&[body], "", &[id(0)]), ["0"]);
}

#[test]
fn bounds_invalid_offsets_and_addresses_fail_closed() {
    let body = data(
        9,
        r#"
assert(readByte('Pool+F')==0 and readByte('Pool+10')==nil)
assert(readInteger('Pool+D')==nil and readBytes('Pool+F',2,true)==nil)
for _,expr in ipairs({1,{},true,'1','Pool+','Pool+#A','Pool+-1','Pool-1','Pool+1+2','[Pool]','Pool+FFFFFFFFFFFFFFFF','Pool+10000000000000000','Pool'..string.char(255),string.rep('X',301)}) do
  assert(readByte(expr)==nil)
end
for _,n in ipairs({0,-1,4097,1.5,'1',false}) do assert(not pcall(readBytes,'Pool',n)) end
assert(readBytes('Pool')==9)
"#,
        "",
    );
    run(&[&body], "", &[id(0)]);
}

#[test]
fn registration_and_unregistration_gate_each_export() {
    let body = r#"[ENABLE]
alloc(Pool,8)
label(Item)
Pool: dd 1
Item: dd 2
{$lua}
assert(readByte('Pool')==nil)
{$asm}
registersymbol(Pool)
{$lua}
assert(readByte('Pool')==1 and readByte('Item')==nil)
{$asm}
registersymbol(Item)
[DISABLE]
{$lua}
assert(readByte('Item')==2)
{$asm}
unregistersymbol(Pool)
{$lua}
assert(readByte('Pool')==nil and readByte('Item')==2)
{$asm}
unregistersymbol(Item)
dealloc(Pool)
{$lua}
assert(readByte('Item')==nil)"#;
    run(&[body], "assert(readByte('Pool')==nil)", &[id(0)]);
}

#[test]
fn duplicate_ids_nested_transitions_and_hooks_use_the_installers_data() {
    let root = data(
        7,
        r#"
local child=AddressList[1]
child.OnActivate=function(target,before)
  assert(memrec==target and readInteger('Pool')==7)
  print('hook',before)
  return true
end
child.Active=true
memrec=child
assert(readInteger('Pool')==7)
child.Active=false
assert(readInteger('Pool')==7)
"#,
        "assert(readInteger('Pool')==7)",
    );
    let child = data(
        8,
        "memrec=AddressList[0]\nprint(readInteger('Pool'))",
        "print(readInteger('Pool'))",
    );
    assert_eq!(
        run(&[&root, &child], "", &[id(0), id(1)]),
        ["hook\ttrue", "8", "hook\tfalse", "8"]
    );
}

#[test]
fn veto_and_reactivation_do_not_leak_into_old_callbacks() {
    let root = r#"[ENABLE]
{$lua}
local child=AddressList[1]
child.OnActivate=function() assert(readByte('Pool')==nil) return false end
assert(not child.setActive(true))
child.OnActivate=nil
child.Active=true
assert(readByte('Pool')==nil)
"#;
    let child = data(
        19,
        r#"
n=(n or 0)+1
print('start',n)
if n==1 then
  createTimer(1,function()
    assert(readInteger('Pool')==19)
    local self=AddressList[1]
    self.Active=false
    assert(readInteger('Pool')==nil)
    self.Active=true
    assert(readInteger('Pool')==nil)
    print('expired')
  end)
else
  createTimer(1,function() print('fresh',readInteger('Pool')) end)
end
"#,
        "assert(readByte('Pool')==19)",
    );
    assert_eq!(
        run(&[root, &child], "", &[id(1)]),
        ["start\t1", "start\t2", "expired", "fresh\t19"]
    );
}

#[test]
fn table_and_unselected_callbacks_do_not_inherit_the_callers_data() {
    let root = data(
        12,
        "button.click()\nAddressList[1].Active=true\nassert(readByte('Pool')==12)",
        "",
    );
    let child = "[ENABLE]\n{$lua}\nassert(readByte('Pool')==nil)";
    run(
        &[&root, child],
        "button=createButton(MainForm)\nbutton.OnClick=function() assert(readByte('Pool')==nil) end",
        &[id(0)],
    );
}

#[test]
fn default_and_ambiguous_or_unapproved_selections_fail_before_init() {
    let body = data(1, "print(1)", "");
    let t = Table::parse(xml(&[&body, &body], "error('initializer')")).unwrap();
    let options = || Session {
        id: Some(id(0)),
        ..Default::default()
    };
    assert_eq!(
        t.run_lua_selected(options())
            .unwrap_err()
            .downcast_ref::<AaBlocker>()
            .unwrap()
            .finding
            .operation,
        "alloc"
    );
    for local in [
        vec![id(1)],
        vec![id(0), id(0)],
        vec![41.into()],
        vec![id(0); 33],
    ] {
        let error = t.run_lua_with_local_data(options(), &local).unwrap_err();
        assert!(!format!("{error:#}").contains("initializer"));
    }
}

#[test]
fn unsupported_or_invalid_layout_fails_before_init() {
    for (row, reason) in [
        ("Pool: dd 1\nPool+1: db 2", "overlap"),
        ("NOP", "unsupported local allocation"),
        ("Pool: dq missing", "unsupported local allocation"),
    ] {
        let body = data(1, "print(1)", "").replace("Pool: dd #1", row);
        let t = Table::parse(xml(&[&body], "error('initializer')")).unwrap();
        let err = t
            .run_lua_with_local_data(
                Session {
                    id: Some(id(0)),
                    ..Default::default()
                },
                &[id(0)],
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("41@0") && err.contains(reason), "{err}");
    }
}

#[test]
fn cli_requires_a_distinct_opt_in_and_rejects_mixed_modes() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(xml(&[&data(37, "print(readByte('Pool'))", "")], "").as_bytes())
        .unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cheat-star"))
            .arg("--run-lua")
            .arg(file.path())
            .args(args)
            .output()
            .unwrap()
    };
    assert_eq!(cli(&["41"]).status.code(), Some(1));
    let out = cli(&["41", "--local-data", "41@0"]);
    assert!(out.status.success(), "{:?}", out.stderr);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["output"][0],
        "37"
    );
    for args in [vec!["--simulate-writes"], vec!["--memory", "missing.json"]] {
        let mut flags = vec!["41", "--local-data", "41"];
        flags.extend(args);
        let result = cli(&flags);
        assert_eq!(result.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&result.stderr).contains("--local-data"));
    }
}

#[test]
fn declaration_only_data_is_zeroed_and_bounded_per_session() {
    let body = "[ENABLE]\nalloc(Pool,1048576)\nregistersymbol(Pool)\n{$lua}\nassert(#readBytes('Pool+FF000',4096,true)==4096)\nassert(readByte('Pool+FFFFF')==0 and readByte('Pool+100000')==nil)\n{$asm}\n[DISABLE]\nunregistersymbol(*)\ndealloc(*)";
    let selected: Vec<_> = (0..9).map(id).collect();
    run(&[body; 8], "", &selected[..8]);
    let t = Table::parse(xml(&[body; 9], "error('initializer')")).unwrap();
    let err = t
        .run_lua_with_local_data(
            Session {
                id: Some(id(0)),
                allowed: &selected[1..],
                ..Default::default()
            },
            &selected,
        )
        .unwrap_err();
    assert!(err.to_string().contains("8 MiB"), "{err}");
}

#[test]
fn library_rejects_image_even_without_writes() {
    let image =
        cheat_star::scan::MemoryImage::parse(include_bytes!("../examples/tour.json")).unwrap();
    let t = Table::parse(xml(&[&data(1, "print(1)", "")], "error('initializer')")).unwrap();
    for simulate in [false, true] {
        let err = t
            .run_lua_with_local_data(
                Session {
                    id: Some(id(0)),
                    image: Some(&image),
                    simulate,
                    ..Default::default()
                },
                &[id(0)],
            )
            .unwrap_err();
        assert!(err.to_string().contains("--memory"), "{err}");
    }
}

fn local_calls(init: &str, enable: &str, disable: &str) -> cheat_star::lua::LocalApiReport {
    let source = data(7, enable, disable);
    let t = Table::parse(xml(&[&source], init)).unwrap();
    t.check_mixed_with_local_data()
        .unwrap()
        .records
        .remove(0)
        .local_api
        .unwrap()
}

#[test]
fn local_catalog_matches_readers_and_separates_image_and_write_functions() {
    use cheat_star::lua::Availability::*;
    let calls = local_calls(
        "error('initializer')",
        "readInteger('Pool')\nReadByte('Pool')\nreadString('Pool')\nreadPointer('Pool')\nWriteInteger('Pool',10)",
        "getMainForm()\nprint(missingHelper())",
    );
    assert_eq!(
        (
            calls.calls,
            calls.available_calls,
            calls.image_calls,
            calls.simulation_calls,
            calls.unresolved_calls
        ),
        (8, 4, 2, 1, 1)
    );
    for (name, expected) in [
        ("readInteger", LocalData),
        ("ReadByte", LocalData),
        ("readString", Memory),
        ("readPointer", Memory),
        ("WriteInteger", Simulation),
        ("getMainForm", Virtual),
        ("print", Offline),
        ("missingHelper", Unresolved),
    ] {
        let group = calls.globals.iter().find(|g| g.name == name).unwrap();
        assert_eq!(group.availability, expected, "{name}");
    }
}

#[test]
fn synthetic_execution_matches_catalog_without_calling_image_functions() {
    let enable = r#"if false then readString('Pool') writeBytes('Pool',1) end
assert(readString==nil and writeBytes==nil)
print(ReadInteger('Pool'),readByte('Pool'))"#;
    let calls = local_calls("", enable, "");
    assert_eq!(
        (
            calls.calls,
            calls.available_calls,
            calls.image_calls,
            calls.simulation_calls
        ),
        (6, 4, 1, 1)
    );
    assert_eq!(run(&[&data(7, enable, "")], "", &[id(0)]), ["7\t7"]);
}

#[test]
fn helper_assignments_are_scoped_to_initializer_and_original_root() {
    let a = data(
        1,
        "fromInit()\nfromSelf()\nfromOther()",
        "function fromSelf() end",
    );
    let b = data(2, "function fromOther() end\nfromOther()\nfromSelf()", "");
    let t = Table::parse(xml(&[&a, &b], "function fromInit() end\nonlyInInit()")).unwrap();
    let r = t.check_mixed_with_local_data().unwrap();
    for (index, (total, assigned, missing, line)) in [(3, 2, "fromOther", 8), (2, 1, "fromSelf", 8)]
        .into_iter()
        .enumerate()
    {
        let api = r.records[index].local_api.as_ref().unwrap();
        assert_eq!(
            (api.calls, api.assigned_calls, api.unresolved_calls),
            (total, assigned, 1)
        );
        let g = api
            .globals
            .iter()
            .find(|g| g.availability == cheat_star::lua::Availability::Unresolved)
            .unwrap();
        assert_eq!(g.name, missing);
        let site = &g.examples[0];
        assert_eq!(
            (site.entry, site.line, site.id.as_deref()),
            (Some(index), line, Some("41"))
        );
    }
}

#[test]
fn no_local_calls_counted_for_comments_methods_and_shadowed_helpers() {
    let a = local_calls(
        "print(1)",
        r#"-- writeInteger(0,0)
local x="readByte('Pool')"
local function readInteger() end
readInteger()
object:readString()
object.someMember()
do local _ENV={} hidden() end"#,
        "",
    );
    assert_eq!(a.calls, 0);
    assert!(a.globals.is_empty());
}

#[test]
fn nested_callbacks_have_original_line_phase_and_bounded_examples() {
    use cheat_star::compat::Phase;
    let api = local_calls(
        "",
        "local function callback()\nreadInteger('Pool')\nend",
        &"readInteger('Pool')\n".repeat(7),
    );
    let g = &api.globals[0];
    assert_eq!((api.calls, g.calls, g.examples.len()), (8, 8, 5));
    assert_eq!(
        (g.examples[0].phase, g.examples[0].line),
        (Phase::Enable, 7)
    );
    assert_eq!(
        (g.examples[1].phase, g.examples[1].line),
        (Phase::Disable, 12)
    );
}

#[test]
fn failed_root_has_no_partial_inventory_and_bad_initializer_has_no_assignments() {
    let first = data(1, "print(1)", "local =");
    let second = data(2, "fromInit()", "");
    let t = Table::parse(xml(&[&first, &second], "function fromInit() end\nlocal =")).unwrap();
    let r = t.check_mixed_with_local_data().unwrap();
    assert!(r.initializer_error.is_some());
    assert!(r.records[0].local_api.is_none());
    let api = r.records[1].local_api.as_ref().unwrap();
    assert_eq!(
        (api.calls, api.assigned_calls, api.unresolved_calls),
        (1, 0, 1)
    );
}

#[test]
fn local_inventory_does_not_change_default_audit_or_expose_arguments() {
    use cheat_star::lua::Availability::Memory;
    let t = Table::parse(xml(&[&data(7, "readInteger('secretArgument')", "")], "")).unwrap();
    let before = t.audit_lua().unwrap();
    let report = t.check_mixed_with_local_data().unwrap();
    assert!(
        !serde_json::to_string(&report)
            .unwrap()
            .contains("secretArgument")
    );
    assert_eq!(before.globals[0].availability, Memory);
    assert_eq!(
        serde_json::json!(before),
        serde_json::json!(t.audit_lua().unwrap())
    );
    assert!(t.check_mixed().unwrap().records[0].local_api.is_none());
}

#[test]
fn two_phases_share_helper_hints_without_hiding_known_functions() {
    let api = local_calls(
        "function print() end",
        "custom()\nprint(1)",
        "function custom() end\ncustom()",
    );
    assert_eq!(
        (api.calls, api.available_calls, api.assigned_calls),
        (3, 1, 2)
    );
    assert_eq!(api.globals[0].name, "custom");
    assert_eq!(api.globals[0].examples.len(), 2);
}
