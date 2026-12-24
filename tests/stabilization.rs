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
 registerCustomTypeLua('Ratio',1,function(x) return x*2 end,function(x) return x//2 end)
 AddressList[0].Value=300
 assert(readByte(0x1000)==150 and readByte(0x1001)==0)
 AddressList[0].Value=42
 assert(readByte(0x1000)==21 and readByte(0x1001)==42)"#,
    );
    assert_eq!(
        t.run_lua_simulated(None, &image(), &[], 0)
            .unwrap()
            .writes
            .unwrap()
            .operations,
        3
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
