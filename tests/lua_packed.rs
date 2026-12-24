use cheat_star::{Table, scan::MemoryImage};

fn fixture(init: &str) -> Table {
    Table::parse(format!(
        r#"<CheatTable><CheatEntries>
    <CheatEntry><ID>1</ID><VariableType>Array of byte</VariableType><ByteLength>4</ByteLength>
    <ShowAsHex>1</ShowAsHex><Address>1000</Address></CheatEntry>
    <CheatEntry><ID>2</ID><VariableType>Binary</VariableType><BitStart>6</BitStart>
    <BitLength>5</BitLength><ShowAsBinary>1</ShowAsBinary><Address>1000</Address></CheatEntry>
    <CheatEntry><ID>3</ID><VariableType>4 Bytes</VariableType><Address>1100</Address>
    <Offsets><Offset>0</Offset></Offsets></CheatEntry>
    </CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"#
    ))
    .unwrap()
}

fn image() -> MemoryImage {
    MemoryImage::parse(
        br#"{"pointer_size":8,"segments":[
      {"address":"1000","bytes":"A5 5A"},
      {"address":"1002","bytes":"00 FF"},
      {"address":"1005","bytes":"42"},
      {"address":"1100","bytes":"00 10 00 00 00 00 00 00"},
      {"address":"1200","bytes":"7F 00 00 00 00 00 00 00 80"},
      {"address":"1300","bytes":"01 00 00 00"}
    ]}"#,
    )
    .unwrap()
}

#[test]
fn ct_fields_and_arrays_read_without_enabling_writes() {
    let t = fixture(
        r#"
local a,b=AddressList[0],AddressList[1]
assert(a.Type==vtByteArray and a.Aob.Size==4 and a.ShowAsHex)
assert(a.Value=='A5 5A 00 FF' and a.NumericalValue==nil)
a.ShowAsHex=false
assert(a:getValue()=='165 90 0 255')
memoryrecord_aob_setSize(a,1)
a.ShowAsHex=true
assert(memoryrecord_aob_getSize(a)==1 and a.NumericalValue==165)
assert(b.Type==vtBinary and b.Binary.Startbit==6 and b.Binary.Size==5)
assert(b.ShowAsBinary and b.Value=='1010' and b.NumericalValue==10)
b.ShowAsBinary=false
assert(b.Value=='10')
assert(writeBytes==nil and writeInteger==nil and a.setValue==nil and memoryrecord_setValue==nil)
assert(not pcall(function() a.Value='11' end))
assert(not pcall(function() b.NumericalValue=1 end))
"#,
    );
    let r = t.run_lua_with_image(None, Some(&image())).unwrap();
    assert!(r.writes.is_none() && serde_json::to_value(r).unwrap().get("writes").is_none());
}

#[test]
fn dynamic_layouts_are_bounded_and_inactive_views_reject_access() {
    fixture(
        r#"
local r=AddressList[2]
r.Type=vtByteArray
local a=r.Aob
assert(a.Size==1)
a.Size=4096
for _,v in ipairs({0,-1,4097,1.5,'1',false}) do
  assert(not pcall(function() a.Size=v end) and a.Size==4096)
end
r.VariableType='Binary'
assert(r.Binary.Size==1 and r.Binary.StartBit==0 and r.Aob==nil)
assert(not pcall(function() a.Size=1 end))
memoryrecord_binary_setStartbit(r,7)
memoryrecord_binary_setSize(r,64)
assert(memoryrecord_binary_getStartbit(r)==7 and memoryrecord_binary_getSize(r)==64)
assert(not pcall(function() r.Binary.Startbit=8 end))
assert(not pcall(function() r.Binary.Startbit=-1 end))
assert(not pcall(function() r.Binary.Size=65 end))
assert(not pcall(function() r.Binary.Size=0 end))
assert(not pcall(function() r.ShowAsBinary=1 end))
local b=r.Binary
r.VarType='Array of byte'
assert(a==r.Aob and a.Size==4096 and not pcall(function() return b.Size end))
r:setType(vtBinary)
assert(r.Binary==b and b.Size==64 and b.Startbit==7)
assert(writeBytes==nil and r.getValue==nil)
"#,
    )
    .run_lua(None)
    .unwrap();
}

#[test]
fn simulated_changes_are_shared_by_views_but_never_persist() {
    let t = fixture(
        r#"
local a,b,p=AddressList[0],AddressList[1],AddressList[2]
assert(a.Value=='A5 5A 00 FF' and b.NumericalValue==10)
b.NumericalValue=31
assert(a.Value=='E5 5F 00 FF' and b.Value=='11111' and p.NumericalValue==0xff005fe5)
b:setValue('0')
assert(a.Value=='25 58 00 FF' and b.Value=='0')
a.Value='?? ? 7F 01'
assert(a.Value=='25 58 7F 01' and readInteger(0x1000)==0x017f5825)
a.ShowAsHex=false
memoryrecord_setValue(a,'65 66 0 255')
assert(readString(0x1000,4)=='AB' and a.Value=='65 66 0 255')
"#,
    );
    let original = t.to_xml().unwrap();
    let mem = image();
    for _ in 0..2 {
        let w = t
            .run_lua_simulated(None, &mem, &[], 0)
            .unwrap()
            .writes
            .unwrap();
        assert_eq!((w.operations, w.bytes), (4, 12));
        assert_eq!(t.to_xml().unwrap(), original);
        assert!(!t.changed());
    }
    fixture("assert(AddressList[0].Value=='A5 5A 00 FF')")
        .run_lua_with_image(None, Some(&mem))
        .unwrap();
}

#[test]
fn unaligned_64_bit_fields_keep_both_boundary_bytes() {
    fixture(
        r#"
local b=AddressList[1]
b.Address=0x1200
b.Binary.Size=64
b.Binary.Startbit=7
assert(b.Value=='0')
b.NumericalValue=-1
assert(b.Value==string.rep('1',64) and b.NumericalValue==-1)
assert(readByte(0x1200)==255 and readByte(0x1208)==255)
b.ShowAsBinary=false
assert(b.Value=='18446744073709551615')
b.Value='0'
assert(readByte(0x1200)==127 and readByte(0x1208)==128 and b.NumericalValue==0)
b.Value='18446744073709551615'
assert(b.NumericalValue==-1)
"#,
    )
    .run_lua_simulated(None, &image(), &[], 0)
    .unwrap();
}

#[test]
fn rejected_edits_are_atomic_and_do_not_count_toward_the_report() {
    let r = fixture(
        r#"
local a,b,p=AddressList[0],AddressList[1],AddressList[2]
for _,op in ipairs({
  function() a.Value='00 FF' end,
  function() a.Value='00 FF AA GG' end,
  function() a.Value='11 22 33 44 55' end,
  function() a.NumericalValue=333 end,
  function() b.Value='102' end,
  function() b.NumericalValue=32 end,
  function() b.NumericalValue=-1 end,
  function() p.Value='4294967296' end,
  function() writeBytes(0x1003,1,2) end,
  function() writeBytes(0x1000,{1,2,256}) end,
  function() writeBytes(0x1000,{[1]=0,[3]=1}) end,
  function() writeByte(0x1000,256) end,
  function() writeInteger('Missing',1) end,
  function() writeBytes(0x1000) end
}) do
  assert(not pcall(op) and a.Value=='A5 5A 00 FF')
end
a.Aob.Size=5
assert(not pcall(a.getValue) and not a.IsReadable)
assert(not pcall(a.setValue,'00 00 00 00 00'))
a.Aob.Size=4
assert(a.Value=='A5 5A 00 FF' and a.IsReadable)
"#,
    )
    .run_lua_simulated(None, &image(), &[], 0)
    .unwrap();
    assert_eq!(r.writes.unwrap().operations, 0);
}

#[test]
fn scalar_and_pointer_edits_update_the_same_image_during_timers() {
    let r = fixture(
        r#"
local p=AddressList[2]
assert(p.CurrentAddress==0x1000)
p.Type=vtByteArray
p.Aob.Size=2
assert(p.Value=='165 90')
p.OnValueChanged=function(r,before,after) print(getTickCount(),before,after) end
createTimer(1,function()
  assert(writePointer(0x1100,0x1300))
  assert(p.CurrentAddress==0x1300 and getAddress('[1100]')==0x1300 and p.Value=='1 0')
  p.Value='255 254'
  assert(readSmallInteger(0x1300)==0xfeff)
end)
createTimer(2,function()
  assert(p.Value=='255 254')
  assert(writeBytes('1300',{1,2,3,4})==4 and readInteger('1300')==0x04030201)
  assert(writeBytes('1300',10,20)==2)
  assert(writeSmallInteger('1300',-1) and readSmallInteger('1300',true)==-1)
  assert(writeInteger('1300',0xffffffff) and readInteger('1300')==0xffffffff)
  assert(writeFloat('1300',1.25) and readFloat('1300')==1.25)
  assert(writeDouble('1200',-1.5) and readDouble('1200')==-1.5)
  assert(writeQword('1200',-2) and readQword('1200')==-2)
end)
"#,
    )
    .run_lua_simulated(None, &image(), &[], 2)
    .unwrap();
    assert_eq!(r.output, ["1\t165 90\t1 0", "2\t1 0\t255 254"]);
    assert_eq!(r.writes.unwrap().operations, 9);
}

#[test]
fn failure_and_write_limits_discard_private_bytes() {
    let mem = image();
    let t = fixture("writeByte('1000',0) error('stop')");
    assert!(t.run_lua_simulated(None, &mem, &[], 0).is_err());
    let t = fixture(
        "assert(readByte('1000')==165) for i=1,4096 do writeByte('1000',1) end assert(not pcall(writeByte,'1000',2) and readByte('1000')==1)",
    );
    assert_eq!(
        t.run_lua_simulated(None, &mem, &[], 0)
            .unwrap()
            .writes
            .unwrap()
            .operations,
        4096
    );
    fixture("assert(readByte('1000')==165)")
        .run_lua_with_image(None, Some(&mem))
        .unwrap();
}

#[test]
fn bad_xml_sizes_are_rejected_on_use_without_blocking_other_rows() {
    let xml=fixture("local a,b=AddressList[0],AddressList[1]; assert(not pcall(a.getValue) and not pcall(b.getValue)); a.Aob.Size=1; b.Binary.Startbit=0; assert(a.Value=='A5' and b.NumericalValue==5)").to_xml().unwrap()
        .replace("<ByteLength>4","<ByteLength>4097").replace("<BitStart>6","<BitStart>8");
    Table::parse(xml)
        .unwrap()
        .run_lua_with_image(None, Some(&image()))
        .unwrap();
}

#[test]
fn maximum_array_size_and_total_byte_budget() {
    let json = serde_json::json!({"pointer_size":4,"segments":[{"address":"1000","bytes":"00".repeat(4096)}]});
    let mem = MemoryImage::parse(&serde_json::to_vec(&json).unwrap()).unwrap();
    let t = fixture(
        r#"
local a=AddressList[0]
a.Aob.Size=4096
local data=readBytes(0x1000,4096,true)
data[4096]=0xff
assert(writeBytes(0x1000,data)==4096 and readByte(0x1fff)==255)
local s=string.rep('00 ',4095)..'42'
for i=1,255 do a.Value=s end
assert(not pcall(writeByte,0x1fff,0) and readByte(0x1fff)==0x42)
assert(a.Value==s)
"#,
    );
    let writes = t
        .run_lua_simulated(None, &mem, &[], 0)
        .unwrap()
        .writes
        .unwrap();
    assert_eq!((writes.operations, writes.bytes), (256, 1024 * 1024));
}

#[test]
fn numeric_assignment_through_pointer_is_private_and_checked() {
    let t = fixture(
        "local p=AddressList[2]; p.Value='4'; assert(readInteger(0x1000)==4 and p.Value=='4'); assert(not pcall(p.setValue,'4294967296') and p.Value=='4')",
    );
    let m = image();
    assert!(t.run_lua_with_image(None, Some(&m)).is_err());
    let run = t.run_lua_simulated(None, &m, &[], 0).unwrap();
    assert_eq!(run.writes.unwrap().bytes, 4);
    assert_eq!(m.memory_page(0x1000).unwrap().byte(0x1000), Some(0xA5));
}
