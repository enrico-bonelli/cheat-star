use cheat_star::{Table, scan::MemoryImage};

fn fixture(init: &str, script: &str) -> Table {
    Table::parse(format!(
        r#"<CheatTable><CheatEntries>
    <CheatEntry><ID>1</ID><GroupHeader>1</GroupHeader><Address>1100</Address>
      <CheatEntries>
        <CheatEntry><ID>2</ID><VariableType>4 Bytes</VariableType><Address>+0</Address></CheatEntry>
      </CheatEntries></CheatEntry>
    <CheatEntry><ID>3</ID><VariableType>Float</VariableType><Address>"demo"+128</Address>
      <Offsets><Offset>20</Offset><Offset>8</Offset></Offsets></CheatEntry>
    <CheatEntry><ID>4</ID><AssemblerScript><![CDATA[{script}]]></AssemblerScript></CheatEntry>
    </CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"#
    ))
    .unwrap()
}

fn demo() -> MemoryImage {
    MemoryImage::parse(include_bytes!("../examples/tour.json")).unwrap()
}

#[test]
fn save_clear_and_restore_a_pointer_by_text_without_touching_xml() {
    let table = fixture(
        r#"
local r = AddressList[2]
local ref, raw = r.Offset, r.OffsetText
local base, saved = r.Address, {}
assert(r.CurrentAddress == 0x3020 and r.Value == '1.5')
for i=0,r.OffsetCount-1 do saved[i+1]=r.OffsetText[i] end
r.Address = '0'
assert(r.AddressString=='0' and r.OffsetCount==0 and raw[0]==nil and ref[0]==nil)
assert(not pcall(r.getValue) and not r.IsReadable)
r.Address = base
r.OffsetCount = #saved
assert(ref[0]==0 and raw[1]=='0')
for i,t in ipairs(saved) do r.OffsetText[i-1]=t end
assert(ref[0]==32 and raw[1]=='8' and r:getValue()=='1.5' and r.IsReadable)
r:setOffsetCount(1)
assert(ref[0]==32 and raw[1]==nil)
r:setOffset(0,-8)
assert(r:getOffset(0)==-8 and raw[0]=='-8' and r.CurrentAddress==0x1ff8)
r.setAddress(0x1128, {32,8})
local address, offsets = r:getAddress()
assert(address=='00001128' and offsets[1]==32 and offsets[2]==8)
offsets[1] = 0
assert(r.Value=='1.5')
"#,
        "",
    );
    let before = table.to_xml().unwrap();
    let image = demo();
    for _ in 0..2 {
        table.run_lua_with_image(None, Some(&image)).unwrap();
        assert_eq!(table.to_xml().unwrap(), before);
        assert_eq!(table.entries[2].address.value, r#""demo"+128"#);
    }
}

#[test]
fn parent_changes_affect_child_reads_and_events_in_a_timer() {
    let table = fixture(
        r#"
local group,r=AddressList[0],AddressList[1]
assert(r.CurrentAddress==0x1100 and r.NumericalValue==100)
r.OnValueChanged=function(sender,old,new)
  assert(sender==r and sender.Value==new)
  print(getTickCount(),old,new)
end
createTimer(10,function()
  group:setAddress('"demo"+128',{32,8})
  assert(r.CurrentAddress==0x3020 and r.NumericalValue==1069547520)
  r.ShowAsHex=true
  assert(r.Value=='3FC00000' and r.NumericalValue==1069547520)
  group.Address=''
  assert(group.IsGroupHeader and not group.IsAddressGroupHeader)
  assert(not pcall(r.getValue))
  group.Address=0x1100
  assert(group.IsAddressGroupHeader and r:getValue()=='00000064')
end)
"#,
        "",
    );
    let run = table.run_lua_for(None, Some(&demo()), &[], 10).unwrap();
    assert_eq!(
        run.output,
        [
            "10\t100\t1069547520",
            "10\t1069547520\t3FC00000",
            "10\t3FC00000\t00000064"
        ]
    );
}

#[test]
fn offset_expressions_follow_current_symbols_and_aa_scope() {
    let t = fixture(
        "",
        r#"[ENABLE]
define(Stride,#16)
{$lua}
local p=AddressList[2]
p.OffsetText[0]='Stride*#2'
p.OffsetText[1]='Shift'
assert(p.Offset[0]==32 and p.Offset[1]==nil)
registerSymbol('Shift',8)
assert(p.Offset[1]==8 and p.Value=='1.5')
createTimer(1,function()
  assert(p.Offset[0]==32 and p.CurrentAddress==0x3020)
  unregisterSymbol('Shift')
  assert(p.Offset[1]==nil and not pcall(p.getValue))
end)
{$asm}
[DISABLE]
{$lua}
local p=AddressList[2]
assert(p.Offset[0]==nil and p.OffsetText[0]=='Stride*#2')
"#,
    );
    t.run_lua_for(Some(4), Some(&demo()), &[], 1).unwrap();
}

#[test]
fn invalid_updates_preserve_the_old_chain_and_read_only_fields() {
    let t = fixture(
        r#"
local r=AddressList[2]
for _,op in ipairs({
  function() r.OffsetCount=-1 end, function() r:setOffsetCount(33) end,
  function() r.OffsetCount=1.5 end, function() r.Offset[2]=1 end,
  function() r.OffsetText[-1]='20' end, function() r.Offset[0]=false end,
  function() r.OffsetText[0]=string.rep('f',65) end,
  function() r.Address=string.rep('a',1025) end,
  function() r.Address=-1 end, function() r.AddressString='0' end,
  function() r:setAddress('1100',{1,2.1}) end,
  function() r.setAddress('1100',{[0]=1}) end,
  function() r:setAddress('1100',{[1]=0,[3]=1}) end,
  function() r.ShowAsSigned=true end, function() r.ShowAsHex=1 end,
  function() r.Value='1' end, function() r.NumericalValue=1 end,
  function() AddressList[3].OffsetCount=1 end
}) do
  assert(not pcall(op))
  assert(r.Address=='"demo"+128' and r.OffsetCount==2 and r.Value=='1.5')
end
r.OffsetCount=32
assert(r.Offset[31]==0 and not pcall(r.getValue))
r.OffsetCount=2
assert(r.Value=='1.5')
"#,
        "",
    );
    t.run_lua_with_image(None, Some(&demo())).unwrap();
}

#[test]
fn legacy_address_calls_use_the_resolved_relative_pointer_base() {
    let t = fixture(
        r#"
local r=AddressList[1]
memoryrecord_setAddress(r,'+28',32,8)
local at, path=memoryrecord_getAddress(r)
assert(at==0x3020 and #path==3 and path[1]==0x1128 and path[2]==32 and path[3]==8)
memoryrecord_setAddress(r,0x1100)
assert(select('#',memoryrecord_getAddress(r))==1 and r.NumericalValue==100)
"#,
        "",
    );
    t.run_lua_with_image(None, Some(&demo())).unwrap();
}

#[test]
fn integer_formats_preserve_signed_values_and_all_64_bits() {
    let image = MemoryImage::parse(
        br#"{"pointer_size":4,"segments":[{"address":"1200","bytes":"FE FF FF FF FF FF FF FF"}]}"#,
    )
    .unwrap();
    for (name, width, decimal) in [
        ("Byte", 1, "254"),
        ("2 Bytes", 2, "65534"),
        ("4 Bytes", 4, "4294967294"),
        ("8 Bytes", 8, "18446744073709551614"),
    ] {
        let expected = "FF".repeat(width - 1) + "FE";
        let t = Table::parse(format!(
            r#"<CheatTable><CheatEntries><CheatEntry>
<VariableType>{name}</VariableType><ShowAsHex>1</ShowAsHex><ShowAsSigned>1</ShowAsSigned>
<Address>1200</Address></CheatEntry></CheatEntries><LuaScript><![CDATA[
local r=AddressList[0]
assert(r.ShowAsHex and r.ShowAsSigned and r.Value=='{expected}' and r.NumericalValue==-2)
r.ShowAsHex=false
assert(r.Value=='-2')
r.ShowAsSigned=false
assert(r.Value=='{decimal}')
local n=r.NumericalValue
assert(math.type(n)=='integer' and n==({width}==8 and -2 or tonumber('{decimal}')))
r.ShowAsHex=true
assert(r:getValue()=='{expected}' and r.NumericalValue==n)
]]></LuaScript></CheatTable>"#
        ))
        .unwrap();
        t.run_lua_with_image(None, Some(&image)).unwrap();
    }
}

#[test]
fn hex_floats_keep_decimal_numbers_even_if_callback_changes_format() {
    let t = fixture(
        r#"
local r=AddressList[2]
assert(r:getValue()=='1.5')
r.OnValueChanged=function(sender,old,new)
  assert(old=='1.5' and new=='3FC00000')
  sender.ShowAsHex=false
  sender.OnValueChanged=nil
end
r.ShowAsHex=true
assert(r.NumericalValue==1.5 and not r.ShowAsHex and r.Value=='1.5')
"#,
        "",
    );
    t.run_lua_with_image(None, Some(&demo())).unwrap();
}

#[test]
fn four_byte_pointers_respect_negative_offsets_and_image_bounds() {
    let image=MemoryImage::parse(br#"{"pointer_size":4,"segments":[{"address":"1100","bytes":"04 20 00 00"},{"address":"2000","bytes":"10 00 00 00"}]}"#).unwrap();
    let t = fixture(
        r#"
local r=AddressList[1]
r.setAddress(0x1100,{-4})
assert(r.CurrentAddress==0x2000 and r.OffsetText[0]=='-4' and r.Value=='16')
r.OffsetText[0]='-#4'
assert(r.Offset[0]==-4)
r.Address=0x100000000
assert(not pcall(r.getCurrentAddress) and not pcall(r.getValue))
r.Address=0x2000
assert(r:getValue()=='16')
"#,
        "",
    );
    t.run_lua_with_image(None, Some(&image)).unwrap();
}

#[test]
fn direct_overrides_work_without_an_image_but_dereferences_do_not() {
    let t = fixture(
        r#"
local r=AddressList[1]
r.Address='Temporary+8'
registerSymbol('Temporary',0x2000)
assert(r.CurrentAddress==0x2008 and r.getValue==nil)
r:setOffsetCount(1)
assert(not pcall(r.getCurrentAddress))
r:setOffsetCount(0)
assert(r.CurrentAddress==0x2008 and not pcall(function() return r.Value end))
"#,
        "",
    );
    t.run_lua(None).unwrap();
}
