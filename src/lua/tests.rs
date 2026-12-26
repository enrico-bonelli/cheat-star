use super::*;

fn table(init: &str, script: &str) -> Table {
    let source = format!(
        r#"<CheatTable CheatEngineTableVersion="45">
    <CheatEntries>
    <CheatEntry><ID>1</ID><Description>"Group"</Description><GroupHeader>1</GroupHeader>
      <CheatEntries><CheatEntry><ID>2</ID><Description>"Score"</Description>
      <VariableType>4 Bytes</VariableType><Address>Player+10</Address></CheatEntry>
      <CheatEntry><ID>3</ID><Description>"Pointer"</Description><VariableType>Float</VariableType>
      <Address>1234</Address><Offsets><Offset>20</Offset><Offset>-8</Offset></Offsets></CheatEntry></CheatEntries>
    </CheatEntry>
    <CheatEntry><ID>4</ID><Description>"Setup"</Description><VariableType>Auto Assembler Script</VariableType>
    <AssemblerScript><![CDATA[{script}]]></AssemblerScript></CheatEntry>
    </CheatEntries>
    <UserDefinedSymbols><SymbolEntry><Name>FixedBase</Name><Address>2000</Address></SymbolEntry></UserDefinedSymbols>
    <LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"#
    );
    Table::parse(source).unwrap()
}

#[test]
fn address_list_reflects_tree_offsets_and_types_without_editing_xml() {
    let t = table(
        r#"
        local list = getAddressList()
        assert(_VERSION=='Lua 5.3' and list==AddressList)
        assert(list.LoadedTableVersion==45 and list.getCount()==4 and #list==4)
        local score=list:getMemoryRecordByID(2)
        assert(list[1]==score and score==list.MemoryRecord[1] and score==list.getMemoryRecord(1))
        assert(score==list:getMemoryRecordByDescription('Score') and score==getMemoryRecordByID(2))
        assert(addresslist_getMemoryRecordByID(list,2)==score)
        assert(score.Type==vtDword and score.VarType=='4 Bytes' and score.Index==1)
        assert(score.Address=='Player+10' and score:getDescription()=='Score')
        local parent=score.Parent
        assert(parent.IsGroupHeader and parent.Count==2 and parent.Child[0]==score)
        assert(parent[1]:getOffset(1)==-8 and parent:getChild(1).Offset[0]==32)
        assert(parent[1].OffsetText[0]=='20' and parent[1].OffsetCount==2)
        score.Address='0'
        assert(score.Address=='0' and not pcall(function() return score.CurrentAddress end))
        assert(not pcall(function() score.CurrentAddress=123 end))
        assert(not pcall(function() return parent[1].CurrentAddress end))
        assert(not pcall(function() return score.Value end))
        assert(list.getMemoryRecordByID(99)==nil)
        print(score.Description,score.ID)
    "#,
        "",
    );
    let xml = t.to_xml().unwrap();
    let result = t.run_lua(None).unwrap();
    assert_eq!(result.output, ["Score\t2"]);
    assert_eq!(t.to_xml().unwrap(), xml);
    assert!(!t.changed());
}

#[test]
fn pure_lua_record_shares_one_vm_and_tears_down_temporary_symbols() {
    let t = table(
        r#"
        assert(memrec==nil and getAddressSafe('Player')==nil)
        assert(getAddress('FixedBase+10')==0x2010)
        assert(getAddressSafe('[FixedBase]+10')==nil)
        registerSymbol('Player',0x1000,true)
        function score() return AddressList[1].CurrentAddress end
    "#,
        r#"{$lua}
counter = 7
[ENABLE]
if syntaxcheck then return end
assert(memrec.ID==4 and memrec.Type==vtAutoAssembler)
print(score(),counter)
registerSymbol('Scratch',getAddress('PLAYER+20'))
[DISABLE]
{$lua}
assert(getAddress('scratch')==0x1020)
unregisterSymbol('SCRATCH')
print(memrec.Description)
{$asm}"#,
    );
    let check = t.check_lua().unwrap();
    assert!(check.errors.is_empty());
    assert_eq!(check.embedded_chunks, 3);
    for _ in 0..2 {
        let run = t.run_lua(Some(4)).unwrap();
        assert_eq!(run.chunks, 4);
        assert_eq!(run.output, ["4112\t7", "Setup"]);
        assert_eq!(run.symbols.len(), 1);
        assert_eq!(run.symbols["player"], 0x1000);
        assert!(t.watch(1).unwrap().symbol().is_some());
    }
}

#[test]
fn compile_only_preserves_block_boundaries_and_errors() {
    let t = table(
        "error('must not run')",
        r#"[ENABLE]
{$lua}
--[=[
{$asm}
[disable]
]=]
local text=[==[
[enable]
{$asm}
]==]
print(text)
{$asm}
[DISABLE]
{$lua}
local broken =
{$asm}"#,
    );
    let report = t.check_lua().unwrap();
    assert_eq!(report.table_chunks, 1);
    assert_eq!(report.embedded_chunks, 2);
    assert_eq!(report.errors.len(), 1);
    let err = &report.errors[0];
    assert_eq!(err.first_line, 15);
    assert_eq!(err.line, Some(16));
    assert_eq!(err.phase, Phase::Disable);
    assert_eq!(err.id.as_deref(), Some("4"));
    let e = t.run_lua(Some(4)).unwrap_err();
    assert!(e.to_string().contains("Disable"));
}

#[test]
fn mixed_records_and_assembler_output_are_not_silently_run() {
    let t = table(
        "error('no partial init')",
        "[ENABLE]\n{$lua}\nprint(1)\n{$asm}\nregistersymbol(item)",
    );
    assert_eq!(t.check_lua().unwrap().mixed_records, 1);
    assert!(
        t.run_lua(Some(4))
            .unwrap_err()
            .to_string()
            .contains("Auto Assembler")
    );
    let t = table("", "{$lua}\nreturn 'text'");
    assert!(
        t.run_lua(Some(4))
            .unwrap_err()
            .to_string()
            .contains("unsupported")
    );
    assert!(t.run_lua(None).is_err());
    assert!(t.run_lua(Some(999)).is_err());
}

#[test]
fn duplicate_ids_are_ambiguous_and_unknown_symbols_are_local() {
    let t = table(
        "assert(AddressList.getMemoryRecordByID(4)==nil)",
        "{$lua}\nprint(1)",
    );
    let t = Table::parse(t.to_xml().unwrap().replace("<ID>2</ID>", "<ID>4</ID>")).unwrap();
    assert!(
        t.run_lua(Some(4))
            .unwrap_err()
            .to_string()
            .contains("Ambiguous")
    );
    assert!(t.run_lua(None).is_ok());
    let t = table(
        "registerSymbol('FixedBase',12); assert(getAddress('fixedbase')==12); registerSymbol('FIXEDBASE',14); assert(getAddress('FixedBase')==14); unregisterSymbol('FixedBase'); assert(getAddress('fixedbase')==0x2000)",
        "",
    );
    assert!(t.run_lua(None).unwrap().symbols.is_empty());
}

#[test]
fn host_interfaces_are_not_in_the_script_environment() {
    table(
        r#"
        assert(os==nil and io==nil and debug==nil and require==nil and package==nil)
        assert(loadfile==nil and dofile==nil and string.dump==nil)
        assert(type(load)=='function' and load('\27Lua')==nil and load('return 1','x','b')==nil)
        assert(load('return io')()==nil and load('return 6*7')()==42)
        assert(_G._G==_G and rawset==nil and setmetatable==nil and getmetatable==nil)
        assert(readInteger==nil and writeInteger==nil and autoAssemble==nil)
        assert(host==nil and rows==nil and coroutine==nil)
        assert(math.floor(7.5)==7 and string.upper('ok')=='OK')
    "#,
        "",
    )
    .run_lua(None)
    .unwrap();
    let lua = vm().unwrap();
    let source = "\u{1b}Lua";
    assert!(
        compile(
            &lua,
            Block {
                phase: Phase::Table,
                first_line: 1,
                source,
                closed_by_asm: false,
            }
        )
        .is_err()
    );
}

#[test]
fn execution_is_bounded_even_inside_protected_calls() {
    for src in [
        "while true do end",
        "while true do pcall(function() while true do end end) end",
    ] {
        let error = table(src, "").run_lua(None).unwrap_err();
        assert!(error.to_string().contains("limit"), "{error:#}");
    }
    assert!(
        table("print(string.rep('x',33000))", "")
            .run_lua(None)
            .is_err()
    );
    assert!(
        table("return string.rep('x',70000000)", "")
            .run_lua(None)
            .is_err()
    );
}

use crate::scan::MemoryImage;

#[test]
fn tour_resolves_the_same_chain_in_xml_brackets_and_lua() {
    let source = include_str!("../../examples/tour.CT");
    let image = MemoryImage::parse(include_bytes!("../../examples/tour.json")).unwrap();
    let t = Table::parse(source.replace(
        "</LuaScript>",
        r#"
        assert(targetIs64Bit())
        local speed = AddressList[2]
        assert(speed:getCurrentAddress() == 0x3020)
        assert(speed.CurrentAddress == getAddress('[["DEMO"+128]+8]+20'))
        assert(speed.CurrentAddress == readPointer(readPointer('demo+128') + 8) + 32)
        assert(speed.NumericalValue == readFloat(speed.CurrentAddress))
        assert(speed:getValue() == '1.5')
        assert(readDouble('12345678') == 12)
        registerSymbol('demo', 0x3000)
        assert(getAddress('demo+20') == 0x3020)
        assert(getAddress('"demo"+100') == 0x1100)
        assert(not pcall(function() speed.Value = '2' end))
        assert(writeInteger == nil and writeBytes == nil and io == nil)
    </LuaScript>"#,
    ))
    .unwrap();
    let run = t.run_lua_with_image(None, Some(&image)).unwrap();
    assert_eq!(run.output, ["Energy\t100", "Movement speed\t1.5"]);
    assert!(!t.changed());
    assert!(
        Table::parse(source.into())
            .unwrap()
            .run_lua(None)
            .unwrap()
            .output
            .is_empty()
    );
}

fn image32() -> MemoryImage {
    MemoryImage::parse(
        br#"{"pointer_size":4,"segments":[
        {"address":"1234","bytes":"00100080 feffffff"},
        {"address":"80000FF8","bytes":"00200000"},
        {"address":"2020","bytes":"0000c03f"},
        {"address":"4102","bytes":"ffff"},
        {"address":"4100","bytes":"80ff"},
        {"address":"4200","bytes":"ffffffffffffffff 00000000"},
        {"address":"4300","bytes":"68c3a90078"},
        {"address":"4400","bytes":"41003dd800de00004200"}
    ]}"#,
    )
    .unwrap()
}

#[test]
fn pointers_and_symbols_are_resolved_again_for_each_record_read() {
    let t = table(
        r#"
        assert(not targetIs64Bit())
        assert(readPointer('1234')==0x80001000)
        assert(getAddress('[[1234]-8]+20')==0x2020)
        assert(AddressList[2].CurrentAddress==0x2020)
        assert(AddressList[2].NumericalValue==1.5)
        registerSymbol('Player', 0x1228)
        assert(AddressList[1].CurrentAddress==0x1238)
    "#,
        r#"[ENABLE]
{$lua}
assert(readInteger('Player+10',true)==-2)
registerSymbol('Player',0x40f0)
assert(AddressList[1].CurrentAddress==0x4100)
assert(AddressList[1].Value==tostring(AddressList[1].NumericalValue))
[DISABLE]
unregisterSymbol('Player')
assert(readInteger('Player+10')==nil)
assert(not pcall(function() return AddressList[1].Value end))"#,
    );
    let run = t.run_lua_with_image(Some(4), Some(&image32())).unwrap();
    assert!(run.symbols.is_empty());
    assert_eq!(run.chunks, 3);
}

#[test]
fn scalar_and_byte_reads_preserve_sign_width_and_order() {
    table(
        r#"
        assert(readShortInteger(0x4100)==128 and readShortInteger('4100',true)==-128)
        assert(readSmallInteger('4100')==65408 and readSmallInteger('4100',true)==-128)
        assert(readInteger('4100')==4294967168 and readInteger('4100', true)==-128)
        assert(readQword('4200')==-1 and math.type(readQword('4200'))=='integer')
        assert(select('#',readInteger('4100'))==1)
        local a,b,c=readBytes('4100',3)
        assert(a==128 and b==255 and c==255)
        local t=readBytes('4100',4,true)
        assert(#t==4 and t[1]==128 and t[4]==255 and t[0]==nil)
        assert(readBytes('4100')==128)
        assert(readString('4300')=='hé')
        assert(readString('4300',1)=='h')
        assert(readString('4400',24,true)=='A😀')
        assert(readString('4400',2,true)=='A')
    "#,
        "",
    )
    .run_lua_with_image(None, Some(&image32()))
    .unwrap();
}

#[test]
fn gaps_limits_and_null_pointers_never_create_values() {
    table(
        r#"
        assert(readBytes('4100',5,true)==nil and readInteger('4101')==nil)
        assert(readBytes('40ff')==nil and readString('4104')==nil)
        assert(readBytes(0)==nil and readInteger(-1)==nil)
        assert(readPointer('4208')==0 and getAddressSafe('[4208]')==nil)
        assert(getAddressSafe('[4101]')==nil and getAddressSafe('[4104]')==nil)
        assert(getAddressSafe('FFFFFFFF+1')==nil)
        assert(getAddressSafe('100000000')==nil)
        assert(not pcall(readBytes, '4100', 4097))
        assert(not pcall(readString, '4100', 65537))
    "#,
        "",
    )
    .run_lua_with_image(None, Some(&image32()))
    .unwrap();
}

#[test]
fn image_parser_rejects_bad_ranges_duplicate_modules_and_bad_hex() {
    for s in [
        r#"{"pointer_size":4,"segments":[]}"#,
        r#"{"pointer_size":4,"segments":[{"address":"FFFFffff","bytes":"0102"}]}"#,
        r#"{"pointer_size":8,"segments":[{"address":"0","bytes":"01"}]}"#,
        r#"{"pointer_size":4,"segments":[{"address":"1","bytes":"0 1"}]}"#,
        r#"{"pointer_size":4,"segments":[{"address":"1","bytes":"é"}]}"#,
        r#"{"pointer_size":4,"segments":[{"address":"1","bytes":"0102"},{"address":"2","bytes":"03"}]}"#,
        r#"{"pointer_size":2,"segments":[{"address":"1","bytes":"00"}]}"#,
        r#"{"pointer_size":8,"segments":[{"address":"1","bytes":"00"}],"modules":[{"name":"game","base":"10"},{"name":"GAME","base":"20"}]}"#,
        r#"{"pointer_size":8,"segments":[{"address":"1","bytes":"00","file":"x"}]}"#,
    ] {
        assert!(MemoryImage::parse(s.as_bytes()).is_err(), "{s}");
    }
}

#[test]
fn registered_offsets_work_in_expressions_entries_and_xml_pointer_chains() {
    let source = r#"<CheatTable><CheatEntries>
    <CheatEntry><VariableType>Float</VariableType><Address>1234</Address>
    <Offsets><Offset>Stride*2</Offset><Offset>-8</Offset></Offsets></CheatEntry>
    <CheatEntry><VariableType>String</VariableType><Length>5</Length><Address>42F0+Stride</Address></CheatEntry>
    </CheatEntries><LuaScript>
        local row = AddressList[0]
        assert(getAddressSafe('2000+Stride')==nil)
        registerSymbol('stride', 16)
        assert(getAddress('2000+STRIDE*2')==row.CurrentAddress)
        assert(row.Value=='1.5')
        assert(AddressList[1].Value=='hé' and AddressList[1].NumericalValue==nil)
        unregisterSymbol('Stride')
        assert(not pcall(row.getValue))
    </LuaScript></CheatTable>"#;
    let t = Table::parse(source.into()).unwrap();
    t.run_lua_with_image(None, Some(&image32())).unwrap();
    assert!(t.watch(0).is_err());
}

#[test]
fn definitions_share_the_offline_resolver_with_image_reads_and_xml_records() {
    let t = table(
        "assert(getAddressSafe('Player')==nil)",
        r#"[ENABLE]
define(Player,FixedBase+#16)
define(ValueAt,Player+10)
define(Stride,#8)
define(Chain,[[1234]-Stride]+20)
{$lua}
assert(getAddress('ValueAt')==0x2020 and readFloat('ValueAt')==1.5)
assert(AddressList[1].CurrentAddress==0x2020)
assert(AddressList[1].NumericalValue==readInteger('ValueAt'))
assert(getAddress('Chain')==AddressList[2].CurrentAddress)
assert(readFloat('Chain')==1.5)
{$asm}
[DISABLE]
{$lua}
assert(getAddressSafe('Player')==nil)
assert(not pcall(AddressList[1].getValue))"#,
    );
    let result = t.run_lua_with_image(Some(4), Some(&image32())).unwrap();
    assert!(result.symbols.is_empty());
    assert!(t.watch(1).unwrap().symbol().is_some());
}

#[test]
fn aa_defines_cannot_mask_table_or_registered_symbols() {
    let t = table("error('early')", "define(FixedBase,1)\n{$lua}\nprint(1)");
    assert_eq!(
        t.check_aa().unwrap().records[0].findings[0].code,
        "duplicate_define"
    );
    assert!(
        t.run_lua(Some(4))
            .unwrap_err()
            .to_string()
            .contains("duplicate_define")
    );
    let t = table(
        "registerSymbol('Player',10)",
        "define(Player,1)\n{$lua}\nprint(1)",
    );
    assert!(
        t.run_lua(Some(4))
            .unwrap_err()
            .to_string()
            .contains("conflicts")
    );
}

#[test]
fn early_return_in_one_block_does_not_skip_the_next_one() {
    let script = "{$lua}
local tag = 'one'
[ENABLE]
print(tag)
do return end
{$asm}
{$lua}
print('two')
[DISABLE]
print('off')
";
    validate_entry_script(script).unwrap();
    let run = table("", script).run_lua(Some(4)).unwrap();
    assert_eq!(run.output, ["one", "two", "off"]);
    assert_eq!(run.chunks, 4);
    // Blocks after `{$asm}` are still checked, on their own.
    let broken = script.replace("print('two')", "print('two'");
    let error = validate_entry_script(&broken).unwrap_err().to_string();
    assert!(
        error.contains("Line 9") || error.contains("Line 8"),
        "{error}"
    );
}
