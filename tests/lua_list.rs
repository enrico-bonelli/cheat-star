use cheat_star::{Table, scan::MemoryImage};

fn fixture(init: &str, script: &str) -> Table {
    Table::parse(format!(
        r#"<CheatTable><CheatEntries>
    <CheatEntry><ID>10</ID><Description>"Group"</Description><GroupHeader>1</GroupHeader>
      <Address>1100</Address><CheatEntries>
        <CheatEntry><ID>11</ID><Description>"Energy"</Description>
          <VariableType>4 Bytes</VariableType><Address>+0</Address></CheatEntry>
        <CheatEntry><ID>12</ID><Description>"Speed"</Description>
          <VariableType>Float</VariableType><Address>"demo"+128</Address>
          <Offsets><Offset>20</Offset><Offset>8</Offset></Offsets></CheatEntry>
      </CheatEntries></CheatEntry>
    <CheatEntry><ID>20</ID><Description>"Other"</Description>
      <VariableType>4 Bytes</VariableType><Address>3020</Address></CheatEntry>
    <CheatEntry><ID>30</ID><Description>"Script"</Description>
      <AssemblerScript><![CDATA[{script}]]></AssemblerScript></CheatEntry>
    </CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"#
    ))
    .unwrap()
}

fn image() -> MemoryImage {
    MemoryImage::parse(include_bytes!("../examples/tour.json")).unwrap()
}

#[test]
fn create_group_and_children_with_both_call_styles_and_reset_between_runs() {
    let t = fixture(
        r#"
local l=getAddressList()
assert(l.Count==5 and #l==5)
local group=l:createMemoryRecord()
assert(group.Index==5 and group.ID==31 and group.Description=='Plugin Address')
assert(group.Address=='0' and group.Type==vtDword and not group.Active)
group.IsGroupHeader=true
group.Description='Stats'
local a=addresslist_createMemoryRecord(l)
a.appendToEntry(group)
a.Description='First'
a.Address='"demo"+100'
local b=l.createMemoryRecord()
b.Description='Second'
b:appendToEntry(group)
b.Address=0x1100
b.Type=vtByte
assert(a.Value=='100' and b.NumericalValue==100)
assert(#l==8 and l.getCount()==8 and addresslist_getCount(l)==8)
assert(group.Count==2 and #group==2 and group.Child[0]==a and group[1]==b)
assert(a.Parent==group and group:getChild(1)==b and group:getChildCount()==2)
assert(l.MemoryRecord[6]==a and l:getMemoryRecordByID(b.ID)==b)
assert(getMemoryRecordByDescription('Stats')==group)
assert(not pcall(function() b.Active=true end))
assert(not pcall(function() b.ID=99 end))
assert(not pcall(function() group.Value='4' end))
assert(not pcall(group.getValue))
"#,
        "",
    );
    let xml = t.to_xml().unwrap();
    for _ in 0..2 {
        t.run_lua_with_image(None, Some(&image())).unwrap();
        assert_eq!(t.entries.len(), 5);
        assert_eq!(t.to_xml().unwrap(), xml);
        assert!(!t.changed());
    }
}

#[test]
fn moves_preserve_preorder_and_follow_later_slots_in_relative_chains() {
    fixture(
        r#"
local l=AddressList
local g,e,s,o,script=l[0],l[1],l[2],l[3],l[4]
local function order(...)
  assert(select('#',...)==#l)
  for i=0,#l-1 do
    local r=select(i+1,...)
    assert(l[i]==r and r.Index==i and l.MemoryRecord[i]==r and l:getMemoryRecord(i)==r)
  end
  assert(l[l.Count]==nil)
end
e.Parent=o
order(g,s,o,e,script)
assert(e.CurrentAddress==0x3020 and e.Value=='1069547520')
assert(g.Count==1 and g[0]==s and g[1]==nil and o[0]==e)
memoryrecord_appendToEntry(o,g)
order(g,s,o,e,script)
assert(o.Parent==g and g.Count==2 and g.Child[1]==o)
o.Parent=nil
order(g,s,script,o,e)
local n=l.createMemoryRecord()
n.IsAddressGroupHeader=true
n.Address=0x1100
o.Parent=n
order(g,s,script,n,o,e)
o.Address='+0'
assert(e.CurrentAddress==0x1100 and e.Value=='100')
n.Parent=g
order(g,s,n,o,e,script)
assert(s.Value=='1.5')
local at,path=memoryrecord_getAddress(s)
assert(at==0x3020 and path[1]==0x1128)
o.Parent=nil
assert(not pcall(e.getCurrentAddress))
e.Parent=g
assert(e.Value=='100')
order(g,s,n,e,script,o)
"#,
        "",
    )
    .run_lua_with_image(None, Some(&image()))
    .unwrap();
}

#[test]
fn duplicate_subtree_uses_fresh_ids_and_independent_metadata_and_links() {
    fixture(
        r#"
local l=AddressList
local g,e,s=l[0],l[1],l[2]
e.Color=0x102030
e.NoCheckbox=true
e.DropDownList.add('100:Full',42)
e.DropDownReadOnly=true
s.OffsetText[0]='#32'
s.OnValueChanged=function() error('callback copied') end
local copy=g:duplicate()
local a,b=copy[0],copy[1]
assert(copy.ID==31 and a.ID==32 and b.ID==33 and l.Count==8)
assert(a.Parent==copy and b.Parent==copy and copy.Count==2)
assert(a.Color==e.Color and a.NoCheckbox and a.Value=='100')
assert(b.OffsetText[0]=='#32' and b.Value=='1.5' and b.OnValueChanged==nil)
assert(a.DropDownList.Data[0]==42 and a.DropDownReadOnly)
a.DropDownList.Data[0]=77
a.DropDownList[0]='0:Empty'
b.Offset[0]=0
assert(e.DropDownList.Data[0]==42 and e.DropDownValue[0]=='100' and s.Offset[0]==32)
assert(getMemoryRecordByDescription('Energy')==nil)
a.Description='Copy'
assert(getMemoryRecordByDescription('Energy')==e)
local shallow=l:duplicateMemoryRecord(g,false)
assert(shallow.Count==0 and shallow.Parent==nil)
local child=e.duplicate()
assert(child.Parent==g and g.Count==3 and child.Index==3 and l[3]==child)
assert(child.DropDownList[0]=='100:Full')
copy:destroy()
assert(l.Count==7 and getMemoryRecordByID(32)==nil)
assert(e.Value=='100')
"#,
        "",
    )
    .run_lua_with_image(None, Some(&image()))
    .unwrap();
}

#[test]
fn deletion_invalidates_saved_handles_and_cannot_retarget_an_image_edit() {
    let r = fixture(
        r#"
local l=AddressList
local g,e,s,o,script=l[0],l[1],l[2],l[3],l[4]
e.Type=vtByteArray
local oldValue,oldAddress,oldWrite=e.getValue,e.getCurrentAddress,e.setValue
local oldOffset=s.OffsetText
memoryrecord_delete(g)
assert(l.Count==2 and l[0]==o and l[1]==script and l[2]==nil and o.Index==0)
assert(not getMemoryRecordByID(10) and not getMemoryRecordByDescription('Energy'))
for _,op in ipairs({
  function() return e.ID end,function() e.Description='Gone' end,
  function() g.delete() end, function() l:deleteMemoryRecord(s) end,
  function() l:duplicateMemoryRecord(e) end, function() o.Parent=e end,
  oldValue,oldAddress,function() oldWrite('00') end,
  function() oldOffset[0]='0' end
}) do assert(not pcall(op)) end
local a=l.createMemoryRecord()
a.Type=vtByteArray
a.Address=0x1100
a.Value='42'
assert(a.Value=='42' and o.Value=='1069547520')
local id=a.ID
l.deleteMemoryRecord(a)
local b=l:createMemoryRecord()
assert(b.ID~=id and l[2]==b and l.Count==3)
b:delete()
assert(l.Count==2 and l[2]==nil)
"#,
        "",
    )
    .run_lua_simulated(None, &image(), &[], 0)
    .unwrap();
    assert_eq!(r.writes.unwrap().operations, 1);
}

#[test]
fn shifting_indices_does_not_change_timer_and_script_owners() {
    let run = fixture(
        r#"
local l=AddressList
local s=l[4]
l[0].delete()
assert(l[1]==s and s.Index==1)
local x=l.createMemoryRecord()
x.Parent=s
x.Address='1100'
x.Description='Created'
"#,
        r#"[ENABLE]
define(LocalName,#16)
{$lua}
assert(memrec.ID==30 and memrec.Index==1 and memrec.Count==1)
local l=AddressList
local created=memrec[0]
l[0].destroy()
assert(memrec.Index==0)
createTimer(1,function()
  assert(memrec==l[0] and getAddress('LocalName')==16)
  assert(created.Value=='100')
  local duplicate=created:duplicate()
  created.delete()
  assert(duplicate.Index==1 and duplicate.Parent==memrec)
  print(memrec.ID,duplicate.Value)
end)
{$asm}
[DISABLE]
{$lua}
assert(memrec==AddressList[0] and memrec.Count==1)
memrec[0].delete()
print(memrec.ID,AddressList.Count)
"#,
    )
    .run_lua_for(Some(30), Some(&image()), &[], 1)
    .unwrap();
    assert_eq!(run.output, ["30\t100", "30\t1"]);
}

#[test]
fn group_cycles_and_script_subtrees_are_rejected_before_mutating_the_list() {
    fixture(
        r#"
local l=AddressList
local g,e,s,o,script=l[0],l[1],l[2],l[3],l[4]
script.Parent=g
for _,op in ipairs({
  function() g.Parent=g end, function() g.Parent=e end,
  function() e.appendToEntry(e) end, function() e:appendToEntry(e) end,
  function() g.appendToEntry({}) end, function() e.Parent=10 end,
  function() g:duplicate() end, function() g:delete() end,
  function() script:destroy() end, function() script:duplicate() end,
  function() e.IsGroupHeader=1 end, function() script.IsGroupHeader=true end
}) do
  assert(not pcall(op))
  assert(g.Parent==nil and g.Count==3 and g[0]==e and g[1]==s and g[2]==script)
  assert(#l==5 and l[0]==g and l[4]==o)
end
local shallow=g:duplicate(false)
assert(shallow.ID==31 and shallow.Count==0)
"#,
        "",
    )
    .run_lua(None)
    .unwrap();
}

#[test]
fn ambiguous_ids_wraparound_and_names_recover_after_removal() {
    let t = Table::parse(
        r#"<CheatTable><CheatEntries>
    <CheatEntry><ID>4294967295</ID><Description>"D"</Description></CheatEntry>
    <CheatEntry><ID>0</ID><Description>"D"</Description></CheatEntry>
    <CheatEntry><ID>0</ID><Description>"D"</Description></CheatEntry>
    </CheatEntries><LuaScript><![CDATA[
local l=AddressList
assert(not getMemoryRecordByID(0) and not getMemoryRecordByDescription('D'))
local x=l:createMemoryRecord()
assert(x.ID==1)
l[1].delete()
local last=l[1]
assert(getMemoryRecordByID(0)==last and not getMemoryRecordByDescription('D'))
l[0].destroy()
assert(getMemoryRecordByDescription('D')==last and l[1]==x)
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    t.run_lua(None).unwrap();
}

#[test]
fn copies_keep_type_specific_views_and_simulated_writes_follow_moved_pointers() {
    let r = fixture(
        r#"
local l=AddressList
local text=l:createMemoryRecord()
text.Address='"demo"+400'
text.Type=vtUnicodeString
text.String.Size=5
text.DropDownLinked=true
text.DropDownLinkedMemrec='Speed'
local s=l[2]
s.DropDownList.Text='1:One'
local copy=text.duplicate()
copy.String.Size=1
assert(text.Value=='Nova' and copy.Value=='N' and copy.DropDownDescription[0]=='One')
s.Parent=text
assert(copy.DropDownValue[0]=='1')
s.Type=vtBinary
s.Binary.Startbit=5
s.Binary.Size=3
local bits=s:duplicate()
assert(bits.Binary.Startbit==5 and bits.Binary.Size==3 and bits.CurrentAddress==0x3020)
bits.Binary.Size=2
bits.NumericalValue=3
assert(s.Binary.Size==3 and s.NumericalValue==3)
bits.Type=vtByteArray
bits.Aob.Size=4
local bytes=bits:duplicate()
bytes.Aob.Size=1
assert(bits.Aob.Size==4 and bytes.Value=='96')
"#,
        "",
    )
    .run_lua_simulated(None, &image(), &[], 0)
    .unwrap();
    assert_eq!(r.writes.unwrap().bytes, 1);
}

#[test]
fn depth_and_creation_budgets_are_checked_before_publishing_changes() {
    fixture(
        r#"
local l=AddressList
local chain=l[0]
for i=1,128 do
  local r=l.createMemoryRecord()
  r.Parent=chain
  chain=r
end
local free=l.createMemoryRecord()
assert(not pcall(free.appendToEntry,chain) and free.Parent==nil and chain.Count==0)
assert(not pcall(function() l[0].Parent=free end) and l[0].Parent==nil)
for i=130,1023 do
  local r=l.createMemoryRecord()
  r.destroy()
end
local before=l.Count
assert(not pcall(l.duplicateMemoryRecord,l[0]) and before==l.Count)
local last=l.createMemoryRecord()
assert(not pcall(l.createMemoryRecord) and l[l.Count-1]==last and #l==before+1)
"#,
        "",
    )
    .run_lua(None)
    .unwrap();
}

#[test]
fn verify_tree_invariants_across_many_moves() {
    fixture(
        r#"
local l, all=AddressList,{}
for i=1,16 do all[i]=l:createMemoryRecord() end
local function check()
  local seen={}
  local n=0
  local function visit(r)
    assert(not seen[r] and r.Index==n and r==l[n] and l.MemoryRecord[n]==r)
    assert(#r.Child==r.Count and #r==r.Count and r.Child[r.Count]==nil)
    seen[r]=true
    n=n+1
    for j=0,r.Count-1 do
      assert(r[j].Parent==r and r[j]==r.Child[j])
      visit(r[j])
    end
  end
  for i=0,l.Count-1 do if not l[i].Parent then visit(l[i]) end end
  assert(n==#l and n==#l.MemoryRecord)
  for _,r in ipairs(all) do assert(seen[r] and getMemoryRecordByID(r.ID)==r) end
end
local seed=2026
local function pick(n)
  seed=seed*48271%2147483647
  return all[seed%n+1]
end
for i=1,75 do
  local r,p=pick(16),pick(20)
  local ancestor,cycle=p,false
  while ancestor do
    if ancestor==r then cycle=true end
    ancestor=ancestor.Parent
  end
  assert(pcall(r.appendToEntry,p)~=cycle)
  check()
end
"#,
        "",
    )
    .run_lua(None)
    .unwrap();
}

#[test]
fn empty_address_list_and_nested_relative_addresses_share_simulated_data() {
    let t = Table::parse(
        r#"<CheatTable><CheatEntries/><LuaScript><![CDATA[
local l=AddressList
assert(l.Count==0)
local g=l:createMemoryRecord()
g.IsGroupHeader=true
g.Address=0x1100
assert(g.IsAddressGroupHeader and not g.IsGroupHeader)
local inner=l:createMemoryRecord()
inner.Parent=g
inner.IsGroupHeader=true
local r=l:createMemoryRecord()
r.Parent=inner
r.Address='+0'
r.Type=vtByteArray
assert(r.Value=='100')
local clone=g.duplicate()
clone[0][0].Value='55'
assert(r.Value=='55')
g.destroy()
assert(l.Count==3 and clone.Index==0 and clone[0][0].Value=='55')
clone.delete()
assert(#l==0 and l[0]==nil)
local again=l.createMemoryRecord()
assert(again.Index==0 and again.ID==6)
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    let run = t.run_lua_simulated(None, &image(), &[], 0).unwrap();
    assert_eq!(run.writes.unwrap().bytes, 1);
}

#[test]
fn nested_script_dependencies_keep_stable_slots_when_the_initializer_reorders_rows() {
    let t = Table::parse(
        r#"<CheatTable><CheatEntries>
    <CheatEntry><ID>1</ID><VariableType>4 Bytes</VariableType></CheatEntry>
    <CheatEntry><ID>2</ID><AssemblerScript><![CDATA[[ENABLE]
{$lua}
assert(memrec.ID==2 and memrec.Index==1)
local other=AddressList[0]
other.Active=true
assert(other.Active and other.Index==2 and memrec.Index==0)
[DISABLE]
{$lua}
print('root',memrec.ID,memrec.Index)]]></AssemblerScript></CheatEntry>
    <CheatEntry><ID>3</ID><AssemblerScript><![CDATA[[ENABLE]
{$lua}
local p=AddressList.createMemoryRecord()
memrec.Parent=p
print('on',memrec.ID,memrec.Index)
[DISABLE]
{$lua}
print('off',memrec.ID,memrec.Index)]]></AssemblerScript></CheatEntry>
    </CheatEntries><LuaScript><![CDATA[
AddressList[0].delete()
AddressList[0].Parent=AddressList[1]
AddressList[1].Parent=nil
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    let result = t.run_lua_with_dependencies(Some(2), None, &[3]).unwrap();
    assert_eq!(result.output, ["on\t3\t2", "root\t2\t0", "off\t3\t2"]);
}
