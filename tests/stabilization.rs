use cheat_star::{
    Table,
    lua::Capability,
    scan::{Kind, MemoryImage},
};

fn table(entries: &str, init: &str) -> Table {
    Table::parse(format!("<CheatTable><CheatEntries>{entries}</CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>")).unwrap()
}
fn script(body: &str) -> String {
    format!(
        "<CheatEntry><ID>1</ID><AssemblerScript><![CDATA[{body}]]></AssemblerScript></CheatEntry>"
    )
}
fn image() -> MemoryImage {
    MemoryImage::parse(br#"{"pointer_size":8,"segments":[{"address":"1000","bytes":"00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00"}]}"#).unwrap()
}

#[test]
fn typed_record_writes_follow_the_layout() {
    for (kind, options, lua) in [
        ("Float", "", "r.Value=1.5; assert(r.NumericalValue==1.5)"),
        (
            "Double",
            "",
            "r.NumericalValue=-3.125; assert(r.NumericalValue==-3.125)",
        ),
        (
            "Fixed point 32 (x1000)",
            "",
            "r.Value=1.125; assert(readInteger(0x1000)==1125)",
        ),
        (
            "Float",
            "<ShowAsHex>1</ShowAsHex>",
            "assert(not pcall(r.setValue,'FF'));r.NumericalValue=1.5;assert(readFloat(0x1000)==1.5)",
        ),
        (
            "Byte",
            "<ShowAsSigned>1</ShowAsSigned><ShowAsHex>1</ShowAsHex>",
            r#"
 for _,input in ipairs({'0XFF','$FF','FF','0xff'}) do r.Value=input;assert(readByte(0x1000)==255 and r.NumericalValue==-1) end
 for _,bad in ipairs({'100','0x0xFF','$0xff','+1','-1'}) do assert(not pcall(r.setValue,bad)) end"#,
        ),
        (
            "String",
            "<Length>4</Length>",
            r#"r.Value='éü'; assert(r.Value=='éü'); assert(not pcall(r.setValue,'café')); r.Value='';assert(r.Value=='' and readInteger(0x1000)==0)"#,
        ),
        (
            "String",
            "<Length>4</Length><Unicode>1</Unicode>",
            r#"r.Value='a🙂b';assert(r.Value=='a🙂b');assert(not pcall(r.setValue,'aa🙂b'));r.Value='Ω';assert(r.Value=='Ω' and readSmallInteger(0x1002)==0)"#,
        ),
    ] {
        let record = format!(
            "<CheatEntry><ID>1</ID><VariableType>{kind}</VariableType>{options}<Address>1000</Address></CheatEntry>"
        );
        let init = format!("local r=AddressList[0];{lua}");
        table(&record, &init)
            .run_lua_simulated(None, &image(), &[], 0)
            .unwrap_or_else(|e| panic!("{kind}: {e:#}"));
    }
}

#[test]
fn recursive_custom_converters_skip_incompatible_children() {
    let rows = r#"<CheatEntry><ID>10</ID><Options moRecursiveSetValue="1"/><GroupHeader>1</GroupHeader><CheatEntries>
 <CheatEntry><ID>11</ID><VariableType>Custom</VariableType><CustomType>Ratio</CustomType><Address>1000</Address></CheatEntry>
 <CheatEntry><ID>12</ID><AssemblerScript>{$lua}
 error('must never execute')</AssemblerScript></CheatEntry>
 <CheatEntry><ID>13</ID><VariableType>Byte</VariableType><Address>1001</Address></CheatEntry>
 </CheatEntries></CheatEntry>"#;
    let t = table(
        rows,
        r#"
 registerCustomTypeLua('Ratio',1,function(x) return x*2 end,function(x) assert(x~=7);return x//2 end)
 AddressList[0].Value=300
 assert(readByte(0x1000)==150 and readByte(0x1001)==0)
 AddressList[0].Value=42
 assert(readByte(0x1000)==21 and readByte(0x1001)==42)
 AddressList[0].Value=7
 assert(readByte(0x1000)==21 and readByte(0x1001)==7)
 assert(not pcall(AddressList[1].setValue,7))"#,
    );
    assert_eq!(
        t.run_lua_simulated(None, &image(), &[], 0)
            .unwrap()
            .writes
            .unwrap()
            .operations,
        4
    );
}

#[test]
fn veto_undoes_parent_script_before_failure_notification() {
    let rows = r#"<CheatEntry><ID>1</ID><Options moBindActivation="1"/><AssemblerScript>[ENABLE]
{$lua}
running=true
{$asm}
[DISABLE]
{$lua}
assert(running)
running=false
</AssemblerScript><CheatEntries><CheatEntry><ID>2</ID><AssemblerScript>{$lua}
error('unexpected activation')</AssemblerScript></CheatEntry></CheatEntries></CheatEntry>"#;
    let t = table(
        rows,
        r#"
 AddressList[1].OnActivate=function() assert(AddressList[0].Active and running);return false end
 function onMemRecPostExecute(r,on,ok)
 if r.ID==1 and not ok then
 assert(running==false and not r.Active)
 error('parent restored')
 end end"#,
    );
    let err = t
        .run_lua_with_dependencies(Some(1), None, &[2])
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("parent restored") && err.contains("vetoed"),
        "{err}"
    );
}

#[test]
fn preflight_looks_past_first_directive() {
    for body in [
        "aobscanmodule(anchor,Demo.bin,12 34)\n[ENABLE]\nanchor:\njmp linked",
        "[ENABLE]\ngame.exe+1234:\njmp destination",
        "[ENABLE]\n1000: db 00\n[DISABLE]\n1000: nop",
    ] {
        let t = table(&script(body), "");
        assert!(
            matches!(t.capability(0), Capability::Blocked { .. }),
            "{:?}",
            t.capability(0)
        );
    }
}
#[test]
fn aliases_and_protected_calls_are_audited_without_execution() {
    let t = table(
        &script("{$lua}\nlocal f=openProcess;f(1);pcall(openProcess,2);xpcall(f,print,3)"),
        "",
    );
    let calls = t.entry_calls(0).unwrap().unwrap();
    assert_eq!(
        calls
            .globals
            .iter()
            .find(|g| g.name == "openProcess")
            .unwrap()
            .calls,
        3
    );
}
#[test]
fn signedness_edit_retains_hex_on_disk() {
    let mut t = table(
        "<CheatEntry><ID>1</ID><VariableType>4 Bytes</VariableType><ShowAsHex>1</ShowAsHex><Address>1000</Address></CheatEntry>",
        "",
    );
    let mut v = t.entries[0].settings().unwrap();
    v.kind = Kind::I32;
    t.configure(0, v).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("signed.CT");
    t.save_copy(&path).unwrap();
    let saved = Table::open(&path).unwrap();
    assert_eq!(saved.watch(0).unwrap().display_note(), Some("raw hex"));
    assert_eq!(saved.watch(0).unwrap().kind, Kind::I32);
}

#[test]
fn image_symbols_cross_record_boundaries_and_unregister_on_disable() {
    let main = script(
        r#"[ENABLE]
define(Amount,1000)
registersymbol(Amount)
Amount: dw 1234
{$lua}
AddressList[1].Active=true
{$asm}
[DISABLE]
Amount: dw 0
unregistersymbol(Amount)
{$lua}
assert(getAddressSafe('Amount')==nil)
"#,
    );
    let other =
        script("{$lua}\nassert(readSmallInteger('Amount')==0x1234)").replace("<ID>1", "<ID>2");
    let t = table(&(main + &other), "");
    let run = t.run_lua_simulated(Some(1), &image(), &[2], 0).unwrap();
    assert!(run.symbols.is_empty());
    assert_eq!(run.writes.unwrap().bytes, 4);
}

const GROUP: &str = r#"<CheatEntry><ID>1</ID><Options moBindActivation="1"/><GroupHeader>1</GroupHeader>
<CheatEntries><CheatEntry><ID>2</ID><AssemblerScript>{$lua}
error('child failure')</AssemblerScript></CheatEntry></CheatEntries></CheatEntry>"#;

#[test]
fn parent_post_hook_sees_inactive_group_on_child_error() {
    let t = table(
        GROUP,
        r#"
    function onMemRecPostExecute(r,on,ok)
      if r.ID==1 and on and not ok and not r.Active then error('inactive parent observed') end
    end"#,
    );
    let err = t
        .run_lua_with_dependencies(Some(1), None, &[2])
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("child failure") && err.contains("inactive parent observed"),
        "{err}"
    );
}

#[test]
fn direct_group_veto_is_recoverable() {
    let driver = script(
        r#"{$lua}
    local parent = AddressList[0]
    for i=1,2 do assert(parent.setActive(true)==false and not parent.Active) end
    "#,
    )
    .replace("<ID>1", "<ID>3");
    let t = table(
        &format!("{GROUP}{driver}"),
        "AddressList[1].OnActivate=function() return false end",
    );
    t.run_lua_with_dependencies(Some(3), None, &[1, 2]).unwrap();
}

#[test]
fn local_candidates_require_a_complete_model_and_valid_lua() {
    let valid = "[ENABLE]\nalloc(Pool,16)\nregistersymbol(Pool)\nPool: dd #1\n{$lua}\nprint('ok')\n{$asm}\n[DISABLE]\nunregistersymbol(*)\ndealloc(*)";
    assert!(matches!(
        table(&script(valid), "").capability(0),
        Capability::LocalCandidate { .. }
    ));
    for (body, init) in [
        (valid.replace("Pool: dd #1", "Pool: nop"), ""),
        (valid.replace("print('ok')", "local ="), ""),
        (valid.to_owned(), "local ="),
        ("[ENABLE]\n1000: db 00\n{$lua}\nlocal =".to_owned(), ""),
    ] {
        let t = table(&script(&body), init);
        assert!(
            matches!(t.capability(0), Capability::Blocked { .. }),
            "{:?}",
            t.capability(0)
        );
    }
}

#[test]
fn forward_symbol_spelling_and_wildcard_are_scoped_to_the_image_record() {
    let body = r#"[ENABLE]
label(mySlot)
registersymbol(MySlot)
1000: db 1
mySlot: db 2
{$lua}
assert(getAddress('myslot')==0x1001)
assert(getNameFromAddress(0x1001)=='MySlot')
registerSymbol('Independent',0x1005)
{$asm}
[DISABLE]
unregistersymbol(*)
{$lua}
assert(getAddressSafe('myslot')==nil and getAddress('Independent')==0x1005)
"#;
    table(&script(body), "")
        .run_lua_simulated(Some(1), &image(), &[], 0)
        .unwrap();
    let conflict = table(&script(body), "registerSymbol('MYSLOT',0x1004)")
        .run_lua_simulated(Some(1), &image(), &[], 0)
        .unwrap_err();
    assert!(
        conflict
            .to_string()
            .contains("conflicts with existing symbol")
    );
    let missing = body.replace("mySlot: db 2", "");
    assert!(
        table(&script(&missing), "")
            .run_lua_simulated(Some(1), &image(), &[], 0)
            .is_err()
    );
}
