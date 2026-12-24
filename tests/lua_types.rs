use cheat_star::{Table, scan::MemoryImage};

fn fixture(init: &str) -> Table {
    Table::parse(format!(
        r#"<CheatTable><CheatEntries>
    <CheatEntry><ID>1</ID><Description>"Score"</Description>
      <VariableType>4 Bytes</VariableType><Address>1000</Address></CheatEntry>
    <CheatEntry><ID>2</ID><VariableType>String</VariableType><Address>2000</Address>
      <Length>5</Length><Unicode>0</Unicode><CodePage>65001</CodePage></CheatEntry>
    <CheatEntry><ID>3</ID><VariableType>String</VariableType><Address>3000</Address>
      <Length>4</Length><Unicode>1</Unicode></CheatEntry>
    <CheatEntry><ID>4</ID><VariableType>String</VariableType><Address>2000</Address>
      <Length>3</Length><CodePage>1</CodePage></CheatEntry>
    <CheatEntry><ID>5</ID><GroupHeader>1</GroupHeader></CheatEntry>
    <CheatEntry><ID>6</ID><AssemblerScript><![CDATA[{{$lua}}
error('never run')]]></AssemblerScript></CheatEntry>
    </CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"#
    ))
    .unwrap()
}

fn image() -> MemoryImage {
    MemoryImage::parse(
        br#"{"pointer_size":8,"segments":[
      {"address":"1000","bytes":"FE FF FF FF 00 00 00 00"},
      {"address":"1100","bytes":"00 00 C0 3F"},
      {"address":"1200","bytes":"00 00 00 00 00 00 28 40"},
      {"address":"1300","bytes":"40 0D 03 00"},
      {"address":"2000","bytes":"68 C3 A9 00 78"},
      {"address":"3000","bytes":"41 00 3D D8 00 DE 00 00"}
    ]}"#,
    )
    .unwrap()
}

#[test]
fn same_record_reads_using_current_type_and_never_edits_table() {
    let t = fixture(
        r#"
local r=AddressList[0]
assert(r:getType()==vtDword and r.VariableType=='4 Bytes' and r.Value=='4294967294')
r.Type=vtByte
assert(r.Value=='254' and r.VarType=='Byte' and r.VariableType=='Byte')
r.ShowAsSigned=true
assert(r.NumericalValue==-2)
r:setType(vtWord)
assert(r:getValue()=='-2' and r.VarType=='2 Bytes')
r.VariableType='8 Bytes'
assert(r.Type==vtQword and r.Value=='4294967294')
memoryrecord_setType(r,vtSingle)
r.Address=0x1100
assert(not r.ShowAsSigned and r.Value=='1.5')
r.VarType='Double'
assert(not pcall(r.getValue) and not r.IsReadable)
r.Address=0x1200
assert(r.Type==vtDouble and r.NumericalValue==12 and r.IsReadable)
r.setType(vtDword)
assert(r.Value=='0')
"#,
    );
    let before = t.to_xml().unwrap();
    let mem = image();
    for _ in 0..2 {
        t.run_lua_with_image(None, Some(&mem)).unwrap();
        assert_eq!(t.to_xml().unwrap(), before);
        assert_eq!(t.watch(0).unwrap().bytes, 4);
        assert!(!t.changed());
    }
}

#[test]
fn string_metadata_changes_byte_count_encoding_and_null_handling() {
    let t = fixture(
        r#"
local r,w=AddressList[1],AddressList[2]
assert(r.Type==vtString and r.String.Size==5 and not r.String.Unicode and not r.String.Codepage)
assert(r.Value=='hé' and r.NumericalValue==nil)
r.String.Size=1
assert(r.Value=='h')
r.String.Size=6
assert(not pcall(r.getValue))
assert(w.String.Unicode and w.String.Size==4 and w.Value=='A😀')
w.String.Size=3
assert(w.Value=='A😀')
memoryrecord_string_setSize(w,1)
assert(w.Value=='A' and memoryrecord_string_getSize(w)==1)
r.Address=w.Address
memoryrecord_string_setUnicode(r,true)
memoryrecord_string_setSize(r,3)
assert(memoryrecord_string_getUnicode(r) and r.Value=='A😀')
local saved=r.String
r.Type=vtWord
assert(r.String==nil and r.NumericalValue==65)
assert(not pcall(function() saved.Size=4 end))
r.Type=vtString
assert(saved==r.String and r.Value=='A😀')
"#,
    );
    t.run_lua_with_image(None, Some(&image())).unwrap();
}

#[test]
fn codepage_metadata_is_explicit_and_never_silently_decoded() {
    let t = fixture(
        r#"
local r=AddressList[3]
assert(r.String.CodePage and r.String.Codepage and not r.String.Unicode and r.String.Size==3)
assert(not pcall(r.getValue))
r.String.Codepage=false
assert(r.Value=='hé')
r.String.Unicode=true
assert(not r.String.Codepage)
r.String.CodePage=true
assert(not r.String.Unicode and not pcall(r.getValue))
r.Address=0x3000
r.String.Unicode=true
assert(not r.String.Codepage and r.Value=='A😀')
"#,
    );
    t.run_lua_with_image(None, Some(&image())).unwrap();
}

#[test]
fn type_and_size_validation_works_without_an_image() {
    fixture(r#"
local r=AddressList[0]
for _,op in ipairs({
  function() r.Type=vtAutoAssembler end, function() r.Type=10 end,
  function() r.VarType='invalid' end, function() r.Type='4 Bytes' end,
  function() r.VariableType=2 end, function() r.Type=1.5 end,
  function() r.CustomTypeName='CK3 Decimal' end, function() r.String={} end,
  function() AddressList[4].Type=vtWord end, function() AddressList[5].Type=vtWord end
}) do
  assert(not pcall(op) and r.Type==vtDword and r.VariableType=='4 Bytes')
end
assert(AddressList[5].Type==vtAutoAssembler and AddressList[5].VariableType=='Auto Assembler Script')
r.VariableType='String'
assert(r.String.Size==1 and not r.String.Unicode and not r.String.Codepage)
local s=r.String
s.Size=4096
assert(not pcall(function() s.Unicode=true end) and not s.Unicode)
s.Size=2048
s.Unicode=true
for _,bad in ipairs({0,-1,false,0.5,'1',2049}) do
  assert(not pcall(function() s.Size=bad end) and s.Size==2048)
end
assert(not pcall(function() s.Unicode=1 end))
assert(not pcall(function() s.Codepage=1 end))
assert(not pcall(function() s.Unknown=true end))
assert(not pcall(function() return r.Value end))
"#).run_lua(None).unwrap();
}

#[test]
fn custom_type_names_use_only_builtin_fixed_point_layouts() {
    fixture(
        r#"
local r=AddressList[0]
r.Type=vtCustom
r.Address='1300'
assert(not pcall(r.getValue))
r.CustomTypeName='CK3 Decimal (4 Bytes)'
assert(r.Value=='2')
r.CustomTypeName='CK3 Percent (4 Bytes)'
assert(r.NumericalValue==200)
r.CustomTypeName='Unregistered'
assert(not pcall(r.getValue) and not r.IsReadable)
r.Type=vtDword
assert(r.CustomTypeName==nil and r.NumericalValue==200000)
"#,
    )
    .run_lua_with_image(None, Some(&image()))
    .unwrap();
}

#[test]
fn timer_reinterprets_an_existing_value_and_delivers_one_event() {
    let t = fixture(
        r#"
local r=AddressList[0]
r.Address=0x2000
r.Type=vtByte
assert(r.Value=='104')
r.OnValueChanged=function(sender,old,new)
  print(getTickCount(),sender.VariableType,old,new)
end
createTimer(1,function()
  r.Type=vtString
  r.String.Size=3
  assert(r:getValue()=='hé' and r.Value=='hé')
end)
"#,
    );
    let run = t.run_lua_for(None, Some(&image()), &[], 1).unwrap();
    assert_eq!(run.output, ["1\tString\t104\thé"]);
}

#[test]
fn unsaved_editor_string_settings_take_priority_over_source_xml() {
    let mut t = fixture("assert(AddressList[1].String.Size==1 and AddressList[1].Value=='h')");
    let mut settings = t.entries[1].settings().unwrap();
    settings.units = 1;
    t.configure(1, settings).unwrap();
    let edited = t.to_xml().unwrap();
    t.run_lua_with_image(None, Some(&image())).unwrap();
    assert_eq!(t.to_xml().unwrap(), edited);
}

#[test]
fn string_aliases_normalize_and_keep_the_previous_type_on_failure() {
    fixture(
        r#"
local r=AddressList[1]
r.Type=vtCodePageString
assert(r.Type==vtString and r.String.Codepage and not r.String.Unicode and not pcall(r.getValue))
r:setType(vtUnicodeString)
r.Address=0x3000
r.String.Size=3
assert(r.VarType=='String' and r.String.Unicode and not r.String.Codepage and r.Value=='A😀')
r.String.Unicode=false
r.String.Size=4096
r.Type=vtByte
assert(not pcall(r.setType,vtUnicodeString) and r.Type==vtByte)
r.Type=vtString
assert(r.String.Size==4096 and not r.String.Unicode)
"#,
    )
    .run_lua_with_image(None, Some(&image()))
    .unwrap();
}

#[test]
fn pointer_type_follows_only_the_explicit_image_width() {
    let t = fixture("local r=AddressList[0]; r.Type=vtPointer; print(r.Type,r.Value)");
    assert!(t.run_lua(None).is_err());
    let short = MemoryImage::parse(
        br#"{"pointer_size":4,"segments":[{"address":"1000","bytes":"FE FF FF FF"}]}"#,
    )
    .unwrap();
    assert_eq!(
        t.run_lua_with_image(None, Some(&short)).unwrap().output,
        ["2\tFFFFFFFE"]
    );
    assert_eq!(
        t.run_lua_with_image(None, Some(&image())).unwrap().output,
        ["3\t00000000FFFFFFFE"]
    );
}
