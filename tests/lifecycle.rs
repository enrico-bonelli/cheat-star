use cheat_star::{Table, scan::MemoryImage};
use std::fmt::Write;

fn table(init: &str, records: &[(u32, &str)]) -> Table {
    let mut xml = String::from("<CheatTable><CheatEntries>");
    for (id, script) in records {
        write!(
            xml,
            r#"<CheatEntry><ID>{id}</ID><Description>"Script {id}"</Description>
<VariableType>Auto Assembler Script</VariableType>
<AssemblerScript><![CDATA[{script}]]></AssemblerScript></CheatEntry>"#
        )
        .unwrap();
    }
    write!(
        xml,
        r#"<CheatEntry><ID>900</ID><Description>"Pointer"</Description>
<VariableType>4 Bytes</VariableType><Address>1000</Address>
<Offsets><Offset>20</Offset><Offset>-8</Offset></Offsets></CheatEntry>
</CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"#
    )
    .unwrap();
    Table::parse(xml).unwrap()
}

const EMPTY: &str = "{$lua}\nassert(memrec ~= nil)";

#[test]
fn callbacks_receive_the_current_state_and_identity_in_order() {
    let t = table(
        r#"
local current = AddressList[0]
assert(memrec==nil and not current.Active and not current:getActive())
function onMemRecPreExecute(r,want) print('pre',r.ID,want) end
function onMemRecPostExecute(r,want,ok) print('post',r.ID,want,ok) end
local function changed(r,before,state)
    assert(memrec==current and current==r and state==r.Active)
    print('callback',before,state)
    return true
end
current.OnActivate = changed
current.OnDeactivate = changed
"#,
        &[(
            7,
            r#"[ENABLE]
{$lua}
assert(not memrec.Active and not memoryrecord_isActive(memrec))
print('enable')
[DISABLE]
{$lua}
assert(memrec.Active and memrec.getActive())
print('disable')"#,
        )],
    );
    let run = t.run_lua(Some(7)).unwrap();
    assert_eq!(run.chunks, 3);
    assert_eq!(
        run.output,
        [
            "pre\t7\ttrue",
            "callback\ttrue\tfalse",
            "enable",
            "post\t7\ttrue\ttrue",
            "callback\tfalse\ttrue",
            "pre\t7\tfalse",
            "callback\ttrue\ttrue",
            "disable",
            "post\t7\tfalse\ttrue",
            "callback\tfalse\tfalse"
        ]
    );
}

#[test]
fn dependencies_are_opt_in_and_restore_the_caller_and_aliases() {
    let t = table(
        "",
        &[
            (
                7,
                r#"[ENABLE]
define(LocalName,#10)
{$lua}
local child = AddressList:getMemoryRecordByID(8)
local saved = memrec
child.Active=true
child:setActive(true)
assert(child.Active and memrec==saved and memrec.ID==7)
assert(getAddress('LocalName')==10 and getAddress('SharedSymbol')==20)
print('back')
[DISABLE]
{$lua}
local child=getMemoryRecordByID(8)
assert(child.Active and getAddressSafe('LocalName')==nil)
child.setActive(false)
assert(not child.Active and getAddressSafe('SharedSymbol')==nil)
assert(memrec.ID==7 and memrec.Active)
"#,
            ),
            (
                8,
                r#"[ENABLE]
define(LocalName,#20)
{$lua}
assert(memrec.ID==8 and not memrec.Active)
registerSymbol('SharedSymbol',getAddress('LocalName'))
print('child')
[DISABLE]
{$lua}
assert(memrec.ID==8 and memrec.Active and getAddressSafe('LocalName')==nil)
unregisterSymbol('SharedSymbol')
print('off')"#,
            ),
            (9, "{$lua}\nerror('unused')"),
        ],
    );
    let before = t.to_xml().unwrap();
    assert!(
        t.run_lua(Some(7))
            .unwrap_err()
            .to_string()
            .contains("not an allowed")
    );
    for _ in 0..2 {
        let run = t.run_lua_with_dependencies(Some(7), None, &[8, 9]).unwrap();
        assert_eq!(run.output, ["child", "back", "off"]);
        assert_eq!(run.chunks, 4);
        assert!(run.symbols.is_empty());
    }
    assert_eq!(before, t.to_xml().unwrap());
    assert!(!t.changed());
}

#[test]
fn leftover_dependencies_release_once_in_reverse_activation_order() {
    let dep = r#"[ENABLE]
{$lua}
print('start',memrec.ID)
[DISABLE]
{$lua}
print('stop',memrec.ID)"#;
    let t = table(
        "",
        &[
            (
                1,
                r#"[ENABLE]
{$lua}
AddressList[2].Active=true
AddressList[1].Active=true
[DISABLE]
{$lua}
print("root off")"#,
            ),
            (2, dep),
            (3, dep),
        ],
    );
    let run = t.run_lua_with_dependencies(Some(1), None, &[2, 3]).unwrap();
    assert_eq!(
        run.output,
        ["start\t3", "start\t2", "root off", "stop\t2", "stop\t3"]
    );
    assert_eq!(run.chunks, 6);
}

#[test]
fn callbacks_can_veto_changes_and_clear_themselves() {
    let t = table(
        "",
        &[
            (
                1,
                r#"{$lua}
local dep = AddressList[1]
dep.OnActivate=function() return false end
assert(dep.setActive(true)==false and not dep.Active)
dep.OnActivate=nil
dep.Active=true
dep.OnDeactivate=function(r,before) if before then r.OnDeactivate=nil end end
assert(not dep:setActive(false) and dep.Active)
dep.Active=false
assert(not dep.Active)
"#,
            ),
            (2, "{$lua}\nprint('ran')"),
        ],
    );
    let run = t.run_lua_with_dependencies(Some(1), None, &[2]).unwrap();
    assert_eq!(run.output, ["ran"]);
    let t = table(
        "AddressList[0].OnActivate=function() end",
        &[(1, "{$lua}\nerror('veto failed')")],
    );
    assert!(
        t.run_lua(Some(1))
            .unwrap_err()
            .to_string()
            .contains("activation vetoed")
    );
    let t = table(
        "AddressList[1].OnDeactivate=function() return false end",
        &[(1, "{$lua}\nAddressList[1].Active=true"), (2, EMPTY)],
    );
    assert!(
        t.run_lua_with_dependencies(Some(1), None, &[2])
            .unwrap_err()
            .to_string()
            .contains("Cleanup vetoed")
    );
}

#[test]
fn preflight_covers_unreached_dependencies_before_running_the_initializer() {
    for (deps, target, expected) in [
        (vec![8], "alloc(pool,8)\n{$lua}\nprint(1)", "Auto Assembler"),
        (vec![8], "[DISABLE]\n{$lua}\nlocal x =", "Disable"),
        (vec![7], EMPTY, "Duplicate"),
        (vec![8, 8], EMPTY, "Duplicate"),
        (vec![900], EMPTY, "no script"),
        (vec![200], EMPTY, "not found"),
    ] {
        let t = table("error('too early')", &[(7, EMPTY), (8, target)]);
        let e = t
            .run_lua_with_dependencies(Some(7), None, &deps)
            .unwrap_err();
        assert!(e.to_string().contains(expected), "{e:#}");
    }
    let t = table("", &[(7, EMPTY), (8, EMPTY), (8, EMPTY)]);
    assert!(
        t.run_lua_with_dependencies(Some(7), None, &[8])
            .unwrap_err()
            .to_string()
            .contains("Ambiguous")
    );
    assert!(t.run_lua_with_dependencies(None, None, &[7]).is_err());
    assert!(
        t.run_lua_with_dependencies(Some(7), None, &[8; 33])
            .is_err()
    );
}

#[test]
fn cyclic_or_failed_nested_execution_cannot_report_success() {
    for (source, message) in [
        ("{$lua}\nAddressList[0].Active=true", "Cyclic activation"),
        ("{$lua}\nerror('dependency failure')", "dependency failure"),
        ("{$lua}\nreturn 'unexpected'", "Auto Assembler output"),
        ("{$lua}\nwhile true do end", "limit"),
    ] {
        let t = table(
            "",
            &[
                (
                    1,
                    "{$lua}\npcall(function() AddressList[1].Active=true end)",
                ),
                (2, source),
            ],
        );
        let error = t
            .run_lua_with_dependencies(Some(1), None, &[2])
            .unwrap_err();
        assert!(error.to_string().contains(message), "{error:#}");
    }
    let t = table(
        "",
        &[
            (
                1,
                "{$lua}\nfor i=1,130 do AddressList[1].Active=true AddressList[1].Active=false end",
            ),
            (2, EMPTY),
        ],
    );
    assert!(
        t.run_lua_with_dependencies(Some(1), None, &[2])
            .unwrap_err()
            .to_string()
            .contains("transition limit")
    );
}

#[test]
fn pointer_metadata_is_copied_and_data_records_cannot_activate() {
    let t = table(
        r#"
local p = getMemoryRecordByID(900)
local address,offsets = p:getAddress()
assert(address=='1000' and #offsets==2 and offsets[1]==32 and offsets[2]==-8)
offsets[1]=0
assert(p.Offset[0]==32 and memoryrecord_getID(p)==900)
assert(p:getType()==vtDword and memoryrecord_getType(p)==vtDword)
assert(memoryrecord_getDescription(p)=='Pointer')
assert(memoryrecord_getScript(AddressList[0])==AddressList[0]:getScript())
assert(not p.Active and not pcall(p.setActive,true))
assert(not pcall(function() p.OnActivate=1 end))
assert(not pcall(function() p.Value='4' end))
assert(not pcall(function() AddressList[0].Active=true end))"#,
        &[(5, EMPTY)],
    );
    t.run_lua(None).unwrap();
}

#[test]
fn dependencies_use_the_same_read_only_image() {
    let image = MemoryImage::parse(include_bytes!("../examples/tour.json")).unwrap();
    let t = table(
        "",
        &[
            (
                1,
                "{$lua}\ngetMemoryRecordByID(3).Active=true\nassert(value==100)",
            ),
            (3, "{$lua}\nvalue=readInteger('demo+100')"),
        ],
    );
    let run = t
        .run_lua_with_dependencies(Some(1), Some(&image), &[3])
        .unwrap();
    assert_eq!(run.chunks, 2);
}

#[test]
fn nested_record_depth_is_bounded_even_when_all_ids_are_allowed() {
    let scripts: Vec<_> = (1..=17)
        .map(|id| format!("{{$lua}}\ngetMemoryRecordByID({}).Active=true", id + 1))
        .collect();
    let records: Vec<_> = scripts
        .iter()
        .enumerate()
        .map(|(i, s)| (i as u32 + 1, s.as_str()))
        .collect();
    let allowed: Vec<_> = (2..=17).collect();
    let t = table("", &records);
    let error = t
        .run_lua_with_dependencies(Some(1), None, &allowed)
        .unwrap_err();
    assert!(error.to_string().contains("transition limit"), "{error:#}");
}

#[test]
fn failed_execution_notifies_post_callback_and_preserves_record_id_in_errors() {
    let t = table(
        r#"
function onMemRecPostExecute(r, wanted, ok)
    if r.ID == 8 and wanted and not ok and not r.Active then error('failed-state observed') end
end"#,
        &[
            (7, "{$lua}\nAddressList[1].Active=true"),
            (8, "{$lua}\nerror('bad')"),
        ],
    );
    let e = t
        .run_lua_with_dependencies(Some(7), None, &[8])
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("#8") && e.contains("failed-state observed"),
        "{e}"
    );
    let t = table(
        "error('too early')",
        &[(7, EMPTY), (8, "[ENABLE]\n{$lua}\nlocal a =")],
    );
    let e = t
        .run_lua_with_dependencies(Some(7), None, &[8])
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("#8") && e.contains("Enable block at line 3"),
        "{e}"
    );
}
