use cheat_star::{Table, scan::MemoryImage};

fn fixture(init: &str) -> Table {
    Table::parse(format!(
        r#"<CheatTable><CheatEntries>
    <CheatEntry><ID>1</ID><Description>"Modes"</Description>
      <VariableType>Byte</VariableType><Address>1000</Address>
      <DropDownList ReadOnly="1" DescriptionOnly="1" DisplayValueAsItem="1">0:Off
1:On: ✅ &amp; ready
*:Other
</DropDownList></CheatEntry>
    <CheatEntry><ID>2</ID><Description>"Linked"</Description>
      <DropDownListLink>Modes</DropDownListLink>
      <DropDownList>9:Local</DropDownList></CheatEntry>
    <CheatEntry><ID>3</ID><Description>"Empty"</Description></CheatEntry>
    </CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"#
    ))
    .unwrap()
}

#[test]
fn ct_lists_expose_split_fields_without_replacing_the_value() {
    let t = fixture(
        r#"
local r=AddressList[0]
local l=r.DropDownList
assert(r.DropDownReadOnly and r.DropDownDescriptionOnly and r.DisplayAsDropDownListItem)
assert(not r.DropDownLinked and r.DropDownLinkedMemrec=='')
assert(l.Count==3 and #l==3 and l:getCount()==r.DropDownCount)
assert(l.Text=='0:Off\n1:On: ✅ & ready\n*:Other\n')
assert(l[1]==l.String[1] and l[1]=='1:On: ✅ & ready')
assert(r.DropDownValue[1]=='1' and r.DropDownDescription[1]=='On: ✅ & ready')
assert(r.DropDownValue[2]=='*' and r.DropDownDescription[3]=='')
assert(r.Value=='1' and r.NumericalValue==1)
r.DropDownList.Text='42:Changed'
assert(r.DropDownCount==1 and r.DropDownValue[0]=='42' and r.Value=='1')
"#,
    );
    let memory =
        MemoryImage::parse(br#"{"pointer_size":8,"segments":[{"address":"1000","bytes":"01"}]}"#)
            .unwrap();
    let xml = t.to_xml().unwrap();
    for _ in 0..2 {
        t.run_lua_with_image(None, Some(&memory)).unwrap();
        assert_eq!(t.to_xml().unwrap(), xml);
    }
}

#[test]
fn text_replacement_line_endings_and_saved_proxies_stay_in_sync() {
    fixture(
        r#"
local r=AddressList[2]
local l,values,descs=r.DropDownList,r.DropDownValue,r.DropDownDescription
assert(l.Text=='' and l.Count==0 and l==r.DropDownList)
l.Text='1:One\r\n\r\n2:Two\rno separator\n:Empty key\n3:'
assert(#l==6 and l.String[1]=='')
assert(values[2]=='2' and descs[2]=='Two')
assert(values[3]=='' and descs[3]=='no separator' and descs[4]=='Empty key')
assert(values[5]=='3' and descs[5]=='')
l.LineBreak='\r\n'
assert(l.getText()=='1:One\r\n\r\n2:Two\r\nno separator\r\n:Empty key\r\n3:\r\n')
l:setText('0:Disabled\n1:Enabled\n\n')
assert(#l==3 and values[0]=='0' and l[2]=='')
l:addText('2:Two\n3:Three')
assert(r.DropDownCount==5 and values[4]=='3')
l:clear()
assert(values[0]=='' and l.Text=='' and #l==0)
"#,
    )
    .run_lua(None)
    .unwrap();
}

#[test]
fn stringlist_methods_integer_data_and_legacy_calls_follow_edits() {
    fixture(
        r#"
local l=AddressList[2].DropDownList
assert(l.add('0:First',41)==0 and strings_add(l,'1:Second')==1)
assert(l:getData(0)==41 and l.Data[1]==0)
l.Data[1]=27
l:insert(1,'2:Between')
assert(#l==3 and l[2]=='1:Second' and strings_getData(l,2)==27)
assert(l:indexOf('0:first')==0 and strings_indexOf(l,'absent')==-1)
l[1]='2:Middle'
l.String[0]='0:Start'
strings_setString(l,2,'1:End')
assert(l.getString(1)=='2:Middle' and strings_getString(l,0)=='0:Start')
l:setData(0,-5)
assert(l.Data[0]==-5 and l.Data[2]==27)
strings_remove(l,'2:middle')
assert(l[1]=='1:End' and l.Data[1]==27 and strings_getCount(l)==2)
strings_delete(l,0)
assert(strings_getText(l)=='1:End\n' and l.Data[0]==27)
strings_setText(l,'2:New')
assert(l.Data[0]==0 and l[0]=='2:New')
strings_clear(l)
assert(#l==0)
"#,
    )
    .run_lua(None)
    .unwrap();
}

#[test]
fn linked_views_resolve_live_targets_while_each_list_remains_private() {
    fixture(
        r#"
local a,b,c=AddressList[0],AddressList[1],AddressList[2]
assert(b.DropDownLinked and b.DropDownLinkedMemrec=='Modes')
assert(b.DropDownCount==3 and b.DropDownList.Count==1 and b.DropDownList[0]=='9:Local')
assert(b.DropDownReadOnly and b.DropDownDescriptionOnly and b.DisplayAsDropDownListItem)
c.DropDownLinkedMemrec='Linked'
c.DropDownLinked=true
local saved=c.DropDownDescription
assert(saved[0]=='Off')
a.DropDownList[0]='0:Replaced'
assert(saved[0]=='Replaced')
a.DropDownReadOnly=false
assert(not c.DropDownReadOnly)
b.DropDownList:add('10:Another')
assert(b.DropDownCount==3)
b.DropDownLinked=false
assert(c.DropDownCount==2 and saved[0]=='Local' and saved[1]=='Another')
c.DropDownLinked=false
assert(c.DropDownList.Text=='' and c.DropDownCount==0)
"#,
    )
    .run_lua(None)
    .unwrap();
}

#[test]
fn missing_ambiguous_and_cyclic_links_recover_after_renaming() {
    fixture(
        r#"
local a,b,c=AddressList[0],AddressList[1],AddressList[2]
local v=b.DropDownValue
a.Description='Renamed'
assert(b.DropDownCount==0 and v[0]=='' and not b.DropDownReadOnly)
b.DropDownLinkedMemrec='Renamed'
assert(v[0]=='0')
c.Description='Renamed'
assert(b.DropDownCount==0)
c.Description='Other'
assert(b.DropDownCount==3)
a.DropDownLinkedMemrec='Linked'
a.DropDownLinked=true
assert(b.DropDownCount==0 and b.DropDownDescription[0]=='' and not b.DropDownReadOnly)
a.DropDownLinkedMemrec='Renamed'
assert(a.DropDownCount==0)
a.DropDownLinked=false
assert(v[0]=='0')
"#,
    )
    .run_lua(None)
    .unwrap();
}

#[test]
fn malformed_edits_and_limits_preserve_the_old_list() {
    fixture(
        r#"
local r=AddressList[0]
local l=r.DropDownList
local text=l.Text
for _,op in ipairs({
  function() r.DropDownCount=4 end, function() l.Count=1 end,
  function() l.Text=111 end, function() l.LineBreak='bad' end,
  function() r.DropDownDescription[0]='invalid' end,
  function() l:add('bad',false) end, function() l.insert(-1,'bad') end,
  function() l.String[3]='bad' end, function() l.Data[0]='bad' end,
  function() l[0]='multi\nline' end, function() l.delete(3) end,
  function() r.DropDownLinkedMemrec=false end, function() r.DropDownReadOnly=1 end,
  function() l.Text=string.rep('x',1048577) end,
  function() l:addText(string.rep('x\n',16384)) end
}) do
  assert(not pcall(op) and l.Text==text and r.DropDownCount==3)
end
assert(l.loadFromFile==nil and l.saveToFile==nil)
"#,
    )
    .run_lua(None)
    .unwrap();
}
