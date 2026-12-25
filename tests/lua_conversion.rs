use cheat_star::{Table, compat::Phase, lua::Availability, scan::MemoryImage};

fn fixture(init: &str, root: &str, dep: &str) -> Table {
    Table::parse(format!(r#"<CheatTable><CheatEntries>
<CheatEntry><ID>11</ID><VariableType>Custom</VariableType><CustomType>Ratio</CustomType><Address>1100</Address></CheatEntry>
<CheatEntry><ID>12</ID><AssemblerScript><![CDATA[{root}]]></AssemblerScript></CheatEntry>
<CheatEntry><ID>13</ID><AssemblerScript><![CDATA[{dep}]]></AssemblerScript></CheatEntry>
</CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"#)).unwrap()
}
fn demo() -> MemoryImage {
    MemoryImage::parse(include_bytes!("../examples/tour.json")).unwrap()
}

#[test]
fn registered_converter_is_address_aware_and_per_session() {
    let t = fixture(
        r#"
assert(getCustomType("ratio")==nil)
function decode(a,b,at) return (a+256*b)/10+at end
function encode(v,at) local x=math.floor((v-at)*10) return x%256,x//256 end
local c=RegisterCustomTypeLua('Ratio',2,'decode','encode',true)
assert(c==GetCustomType('RATIO') and c.name=='Ratio' and c.scriptUsesFloat)
assert(c.ByteSize==2 and c.CustomTypeType==1)
local b=c:valueToByteTable(43.5,10)
assert(b[1]==79 and b[2]==1 and c.byteTableToValue(b,10)==43.5)
assert(not pcall(function() c.name='Other' end))
local r=AddressList[0]
assert(r.NumericalValue==0x1100+10 and tonumber(r.Value)==r.NumericalValue and r.IsReadable)
assert(not pcall(function() r.Value='20.5' end))
r.Address='1103'
assert(not pcall(r.getValue) and not r.IsReadable)
assert(registerCustomTypeLua('ratio',1,function(x) return x end,function(x) return x end)==c)
assert(c.ByteSize==1 and not c.scriptUsesFloat and r.Value=='0')
"#,
        "",
        "",
    );
    let xml = t.to_xml().unwrap();
    for _ in 0..2 {
        t.run_lua_with_image(None, Some(&demo())).unwrap();
    }
    assert_eq!(xml, t.to_xml().unwrap());
}

#[test]
fn simulated_custom_edits_notify_once_and_do_not_change_the_source() {
    let t = fixture(
        r#"
registerCustomTypeLua('Ratio',4,
  function(a,b,c,d,at) assert(at==0x1100) return string.unpack('<i4',string.char(a,b,c,d))/100 end,
  function(v,at) assert(at==0x1100) return string.byte(string.pack('<i4',math.floor(v*100)),1,4) end,true)
local r=AddressList[0]
assert(r.NumericalValue==1)
local changes=0
r.OnValueChanged=function(row,old,new)
  assert(row==r and tonumber(old)==1 and tonumber(new)==-2.25)
  changes=changes+1
end
r.Value='-2.25'
assert(r.NumericalValue==-2.25 and changes==1 and readInteger(0x1100,true)==-225)
r.NumericalValue=-2.25
assert(r.NumericalValue==-2.25 and changes==1)
"#,
        "",
        "",
    );
    let image = demo();
    let w = t
        .run_lua_simulated(None, &image, &[], 0)
        .unwrap()
        .writes
        .unwrap();
    assert_eq!((w.operations, w.bytes), (2, 8));
    assert_eq!(
        fixture("print(readInteger(0x1100))", "", "")
            .run_lua_with_image(None, Some(&image))
            .unwrap()
            .output,
        ["100"]
    );
}

#[test]
fn failed_conversions_are_bounded_and_do_not_commit_partial_bytes() {
    let t = fixture(
        r#"
local r=AddressList[0]
local c
local function bad() return 1,256 end
local function recursive() return r.NumericalValue end
c=registerCustomTypeLua('Ratio',2,recursive,bad)
assert(not pcall(r.getValue) and not r.IsReadable)
assert(not pcall(c.byteTableToValue,{1,2,3}))
assert(not pcall(c.byteTableToValue,{[2]=3}))
assert(not pcall(function() r.Value=12 end))
assert(not pcall(function() c.valueToByteTable(1.5) end))
assert(not pcall(registerCustomTypeLua,'Ratio',17,bad,bad))
assert(not pcall(registerCustomTypeLua,'Ratio',0,bad,bad))
assert(not pcall(registerCustomTypeLua,'Ratio',2,'noSuchCallback',bad))
registerCustomTypeLua('Ratio',2,function() return 0/0 end,function() return 1 end,true)
assert(not pcall(r.getValue) and not pcall(r.setValue,2))
registerCustomTypeLua('Ratio',2,function(a,b) return a+b*256 end,bad)
assert(r.NumericalValue==100 and r.IsReadable and readInteger(0x1100)==100)
"#,
        "",
        "",
    );
    let run = t.run_lua_simulated(None, &demo(), &[], 0).unwrap();
    assert_eq!(run.writes.unwrap().bytes, 0);
}

#[test]
fn allowed_provider_supplies_the_converter_and_keeps_its_own_aliases() {
    let t = fixture(
        "",
        r#"[ENABLE]
define(scale,#3)
{$lua}
local dep=getMemoryRecordByID(13)
dep.Active=true
dep.Active=true
assert(AddressList[0].NumericalValue==200)
assert(memrec.ID==12 and getAddress("scale")==3)
[DISABLE]
{$lua}
print('root')"#,
        r#"[ENABLE]
define(scale,#2)
{$lua}
registerCustomTypeLua('Ratio',1,function(a)
  assert(memrec.ID==13)
  return a*getAddress('scale')
end,function(n) return n//getAddress('scale') end)
[DISABLE]
{$lua}
print('provider')"#,
    );
    assert!(t.run_lua_with_image(Some(12), Some(&demo())).is_err());
    let run = t
        .run_lua_with_dependencies(Some(12), Some(&demo()), &[13])
        .unwrap();
    assert_eq!(run.output, ["root", "provider"]);
    let events: Vec<_> = run
        .dependencies
        .iter()
        .map(|d| (d.caller_id, d.record_id, d.active, d.cleanup))
        .collect();
    assert_eq!(
        events,
        [(Some(12), 13, true, false), (None, 13, false, true)]
    );
}

#[test]
fn static_references_resolve_literal_ids_without_authorizing_them() {
    let t = fixture(
        "getMemoryRecordByID(11)\n-- getMemoryRecordByID(77)\ngetMemoryRecordByID(dynamic)",
        "[ENABLE]\n{$lua}\nAddressList.getMemoryRecordByID(13)\n[DISABLE]\ngetMemoryRecordByID(99)",
        "{$lua}\nerror('must not run')",
    );
    let r = t.audit_lua().unwrap();
    assert!(r.reference_index_partial);
    assert_eq!(r.record_references.len(), 3);
    assert_eq!(r.record_references[&11].matching_entries, [0]);
    assert!(r.record_references[&11].script_entries.is_empty());
    assert_eq!(r.record_references[&13].script_entries, [2]);
    assert!(r.record_references[&99].matching_entries.is_empty());
    let e = &r.record_references[&99].examples[0];
    assert_eq!((e.phase, e.entry, e.line), (Phase::Disable, Some(1), 5));
    let repeated = Table::parse(t.to_xml().unwrap().replace("<ID>12</ID>", "<ID>13</ID>")).unwrap();
    assert_eq!(
        repeated.audit_lua().unwrap().record_references[&13].matching_entries,
        [1, 2]
    );
}

#[test]
fn stream_round_trip_uses_little_endian_and_checked_positions() {
    fixture(
        r#"
local s=CreateMemoryStream()
assert(s.Size==0 and s.Position==0 and s.loadFromFile==nil and s.saveToFile==nil)
s:writeByte(255)
s.writeWord(0x1234)
s.writeDword(0xffffffff)
s.writeQword(-7)
s.writeFloat(1.5)
s.writeDouble(-2.25)
s.writeString('hello',true)
s.writeAnsiString('alpha\0beta')
s.write({3,5,7},2)
local last=s.Position
assert(last==s.Size and readByteLocal(s.Memory,true)==-1)
assert(readIntegerLocal(s.Memory+3,true)==-1 and readQwordLocal(s.Memory+7)==-7)
assert(readSmallIntegerLocal(s.Memory+1)==0x1234)
assert(readDoubleLocal(s.Memory+19)==-2.25)
s:setPosition(0)
assert(s.readByte()==255 and s:readWord()==0x1234)
assert(s.readDword()==0xffffffff and s.readQword()==-7)
assert(s.readFloat()==1.5 and s.readDouble()==-2.25)
assert(s.readString(6)=='hello' and s.readAnsiString()=='alpha\0beta')
local data=s.read(2)
assert(data[1]==3 and data[2]==5 and s.Position==last)
assert(not pcall(s.readByte) and s.Position==last)
s.Position=0
s.writeWord(0)
assert(s.Size==last)
s.clear()
assert(s.getSize()==0 and s.getPosition()==0)
"#,
        "",
        "",
    )
    .run_lua(None)
    .unwrap();
}

#[test]
fn stream_tokens_expire_and_invalid_ranges_preserve_state() {
    fixture(
        r#"
local s=createMemoryStream()
s.Size=4
local addr=s.Memory
assert(readIntegerLocal(addr)==0 and readIntegerLocal(0x1100)==nil)
s.write({1,2,3,4})
assert(not pcall(function() s.Memory=0 end))
assert(not pcall(function() s.Position=-1 end))
assert(not pcall(function() s.Size=2097153 end))
assert(not pcall(s.write,{1,256}))
assert(s.Size==4 and s.Position==4 and readIntegerLocal(addr)==0x04030201)
s.Size=2
s.Size=4
assert(s.Position==2 and readIntegerLocal(addr)==0x0201)
local d=createMemoryStream()
assert(not pcall(d.copyFrom,s,3) and s.Position==2 and d.Position==0)
d:copyFrom(s,0)
assert(d.Position==4 and s.Position==4 and readIntegerLocal(d.Memory)==0x0201)
s.destroy()
s:destroy()
assert(not pcall(function() s.readWord() end) and readByteLocal(addr)==nil)
local next=createMemoryStream()
next.Size=4
assert(next.Memory~=addr and readBytesLocal(addr,1)==nil)
"#,
        "",
        "",
    )
    .run_lua(None)
    .unwrap();
}

#[test]
fn copying_between_an_image_and_stream_requires_an_explicit_destination() {
    let t = fixture(
        r#"
local s=createMemoryStream()
s.Size=8
local p=s.Memory
assert(copyMemory('"demo"+100',4,p,1)==p)
assert(readQwordLocal(p)==100 and s.Position==0)
assert(copyMemory(p,4,p+1,3)==p+1)
assert(readIntegerLocal(p+1)==100)
assert(copyMemory(p,4,p+6,3)==nil and readByteLocal(p+6)==0)
assert(copyMemory(0x1100,8,p,1)==nil)
assert(copyMemory(0x1100,4,nil,1)==nil)
if cheatStarSimulation then
  assert(copyMemory(p,4,0x1100,2)==0x1100 and readInteger(0x1100)==25700)
  assert(copyMemory(0x1100,4,0x3020)==0x3020 and readInteger(0x3020)==25700)
else
  assert(not pcall(copyMemory,p,4,0x1100,2) and readInteger(0x1100)==100)
end
"#,
        "",
        "",
    );
    let img = demo();
    t.run_lua_with_image(None, Some(&img)).unwrap();
    let w = t
        .run_lua_simulated(None, &img, &[], 0)
        .unwrap()
        .writes
        .unwrap();
    assert_eq!((w.operations, w.bytes), (2, 8));
    t.run_lua_with_image(None, Some(&img)).unwrap();
}

#[test]
fn resource_limits_survive_repeated_buffer_creation_and_destruction() {
    for source in [
        "for i=1,257 do createMemoryStream().destroy() end",
        "for i=1,5 do local s=createMemoryStream() s.Size=2097152 end",
        "local s=createMemoryStream() for i=1,33 do s.Size=2097152 s.clear() end",
        "for i=1,257 do registerCustomTypeLua('n'..i,1,print,print) end",
    ] {
        let err = fixture(source, "", "").run_lua(None).unwrap_err();
        assert!(err.to_string().contains("limit"), "{err:#}");
    }
}

#[test]
fn audit_distinguishes_streams_images_and_unavailable_native_types() {
    let r = fixture(
        "createMemoryStream() getCustomType('x') registerCustomTypeLua() copyMemory() registerCustomTypeAutoAssembler() executeCodeEx()",
        "",
        "",
    )
    .audit_lua()
    .unwrap();
    assert_eq!(r.unresolved_calls, 1);
    for g in r.globals {
        let expected = match g.name.as_str() {
            "copyMemory" => Availability::Memory,
            "executeCodeEx" => Availability::Unresolved,
            _ => Availability::Offline,
        };
        assert_eq!(
            g.availability, expected,
            "unexpected availability for {}",
            g.name
        );
    }
}

#[test]
fn nested_dependency_cycle_identifies_the_whole_path() {
    let source = fixture(
        "",
        "{$lua}\ngetMemoryRecordByID(13).Active=true",
        "{$lua}\ngetMemoryRecordByID(12).Active=true",
    );
    let err = source
        .run_lua_with_dependencies(Some(12), None, &[13])
        .unwrap_err();
    assert!(err.to_string().contains("12 -> 13 -> 12"), "{err:#}");
}

#[test]
fn vetoed_and_repeated_changes_do_not_create_dependency_events() {
    let t = fixture(
        "",
        r#"{$lua}
local child=getMemoryRecordByID(13)
child.OnActivate=function() return false end
child.Active=true
assert(not child.Active)
child.OnActivate=nil
child.Active=true
child.Active=false
child.Active=false"#,
        "{$lua}\nprint(memrec.ID)",
    );
    let run = t.run_lua_with_dependencies(Some(12), None, &[13]).unwrap();
    let events: Vec<_> = run
        .dependencies
        .iter()
        .map(|d| (d.caller_id, d.record_id, d.active, d.cleanup))
        .collect();
    assert_eq!(
        events,
        [(Some(12), 13, true, false), (Some(12), 13, false, false)]
    );
}
