use cheat_star::{Table, scan::MemoryImage};

fn fixture(init: &str, root: &str, dep: &str) -> Table {
    Table::parse(format!(r#"<CheatTable><CheatEntries>
    <CheatEntry NoCheckbox="1"><ID>1</ID><Description>"Root"</Description><Color>AA11FF</Color><AssemblerScript><![CDATA[{root}]]></AssemblerScript></CheatEntry>
    <CheatEntry><ID>2</ID><Description>"Child"</Description><AssemblerScript><![CDATA[{dep}]]></AssemblerScript></CheatEntry>
    <CheatEntry><ID>3</ID><Description>"Score"</Description><Address>Player</Address><VariableType>4 Bytes</VariableType></CheatEntry>
    </CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"#)).unwrap()
}

#[test]
fn periodic_one_shot_arguments_and_ties_use_virtual_time() {
    let t = fixture(
        r#"
assert(getTickCount()==0)
local t=createTimer()
assert(t.Enabled and t.Interval==1000 and t.OnTimer==nil)
t.Interval=10
t.OnTimer=function(sender)
  assert(sender==t and memrec==nil)
  print('periodic',getTickCount())
end
local once=createTimer(20,function(a,b,c)
  assert(a==1 and b==nil and c=='last')
  print('once',getTickCount())
  createTimer(5,function() print('nested',getTickCount()) end)
end,1,nil,'last')
createTimer(30,function()
  assert(not pcall(function() return once.Enabled end))
  t.destroy()
end)
"#,
        "",
        "",
    );
    let plain = t.run_lua(None).unwrap();
    assert!(plain.timers.is_none() && plain.output.is_empty());
    assert!(serde_json::to_value(plain).unwrap().get("timers").is_none());
    for _ in 0..2 {
        let run = t.run_lua_for(None, None, &[], 40).unwrap();
        assert_eq!(
            run.output,
            [
                "periodic\t10",
                "periodic\t20",
                "once\t20",
                "nested\t25",
                "periodic\t30"
            ]
        );
        let report = run.timers.unwrap();
        assert_eq!((report.elapsed_ms, report.callbacks), (40, 6));
        assert_eq!(run.chunks, 1);
    }
}

#[test]
fn changing_intervals_disabling_and_destroying_remove_old_deadlines() {
    let t = fixture(
        r#"
local t=createTimer(nil,false)
timer_setInterval(t,3)
local function first(sender)
  print(getTickCount())
  sender:setInterval(7)
  sender.setOnTimer(function(self)
    print(getTickCount())
    self.Enabled=false
  end)
end
timer_onTimer(t,first)
assert(t:getOnTimer()==first and t.getInterval()==3)
assert(not t:getEnabled())
timer_setEnabled(t,true)
createTimer(11,function()
  assert(not timer_getEnabled(t))
  t:setEnabled(true)
end)
local cancelled=createTimer(3,function() error('late') end)
cancelled:destroy()
cancelled.destroy()
local paused=createTimer()
paused.OnTimer=function() error('disabled') end
paused.Interval=0
local same
createTimer(10,function() same.destroy() end)
same=createTimer(10,function() error('should be cancelled') end)
"#,
        "",
        "",
    );
    let run = t.run_lua_for(None, None, &[], 50).unwrap();
    assert_eq!(run.output, ["3", "10", "18"]);
    assert_eq!(run.timers.unwrap().callbacks, 5);
}

#[test]
fn callbacks_inherit_record_context_and_expire_with_the_dependency() {
    let root = r#"[ENABLE]
define(LocalName,#10)
{$lua}
local child=getMemoryRecordByID(2)
createTimer(5,function()
  assert(memrec.ID==1 and memrec.Active and getAddress('LocalName')==10)
  child.Active=true
  assert(memrec.ID==1 and getAddress('LocalName')==10)
end)
createTimer(12,function() child.Active=false end)
{$asm}
[DISABLE]
{$lua}
assert(not getMemoryRecordByID(2).Active)
assert(getAddressSafe('LocalName')==nil)
print('off',getTickCount())"#;
    let dep = r#"[ENABLE]
define(LocalName,#20)
{$lua}
local t=createTimer(nil,true)
t.Interval=3
t.OnTimer=function()
  assert(memrec.ID==2 and memrec.Active)
  print(getAddress('LocalName'),getTickCount())
end
[DISABLE]
{$lua}
print('cancel',getTickCount())"#;
    let t = fixture("", root, dep);
    let error = t
        .run_lua_for(Some(1), None, &[], 20)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("not an allowed") && error.contains("5 ms"),
        "{error}"
    );
    let run = t.run_lua_for(Some(1), None, &[2], 20).unwrap();
    assert_eq!(run.output, ["20\t8", "20\t11", "cancel\t12", "off\t20"]);
    assert_eq!(run.chunks, 4);
    assert_eq!(run.timers.unwrap().callbacks, 4);
}

#[test]
fn dynamic_metadata_and_duplicate_lookups_are_local_to_the_vm() {
    let t = fixture(
        r#"
local a,b,c=AddressList[0],AddressList[1],AddressList[2]
assert(a.Description=='Root' and a.Color==0xaa11ff and a.NoCheckbox)
assert(not b.NoCheckbox)
createTimer(1,function()
  a:setDescription('Child')
  c.Description='Child'
  assert(getMemoryRecordByDescription('Child')==nil)
  memoryrecord_setDescription(c,'Score')
  assert(getMemoryRecordByDescription('Child')==nil)
  b.setDescription('Other')
  assert(getMemoryRecordByDescription('Child')==a)
  assert(getMemoryRecordByDescription('Root')==nil)
  assert(AddressList:getMemoryRecordByDescription('Other')==b)
  memoryrecord_setColor(a,0xff00)
  a.NoCheckbox=false
  assert(not pcall(function() a.Address='invalid' end))
  assert(not pcall(function() a.Description=42 end))
  assert(not pcall(function() a.NoCheckbox=1 end))
  assert(not pcall(function() a.Color=0x100000000 end))
end)
createTimer(2,function() print(a.getDescription(),a.Color,a.NoCheckbox) end)
"#,
        "",
        "",
    );
    let before = t.to_xml().unwrap();
    for _ in 0..2 {
        let run = t.run_lua_for(None, None, &[], 2).unwrap();
        assert_eq!(run.output, ["Child\t65280\tfalse"]);
    }
    assert_eq!(t.to_xml().unwrap(), before);
    assert!(!t.changed());
}

#[test]
fn changes_are_observed_once_per_changed_image_read() {
    let image = MemoryImage::parse(
        br#"{"pointer_size":8,"segments":[{"address":"1000","bytes":"0a00000014000000"}]}"#,
    )
    .unwrap();
    let t = fixture(
        r#"
local score=getMemoryRecordByID(3)
assert(not score.IsReadable and not pcall(score.getValue))
score.OnValueChanged=function(r,old,new)
  assert(r==score and r.IsReadable and r.Value==new)
  print('changed',old,new,getTickCount())
end
registerSymbol('Player',0x1000)
assert(score.Value=='10' and score.IsReadable)
createTimer(1,function()
  registerSymbol('Player',0x1004)
  assert(score.NumericalValue==20 and score.getValue()=='20')
  unregisterSymbol('Player')
  assert(not pcall(score.getValue) and not score.IsReadable)
  registerSymbol('Player',0x1000)
  assert(score.Value=='10')
end)
"#,
        "",
        "",
    );
    let run = t.run_lua_for(None, Some(&image), &[], 1).unwrap();
    assert_eq!(run.output, ["changed\t10\t20\t1", "changed\t20\t10\t1"]);
}

#[test]
fn timer_errors_limits_and_boundaries_are_explicit() {
    for (script, ms, message) in [
        ("createTimer(1,function() error('fault') end)", 10, "fault"),
        (
            "createTimer(1,function() while true do end end)",
            10,
            "limit",
        ),
        ("for i=1,257 do createTimer() end", 0, "creation limit"),
        (
            "local t=createTimer() t.Interval=1 t.OnTimer=function() end",
            4097,
            "callback limit",
        ),
        ("createTimer(0,function() end)", 1, "positive delay"),
        ("createTimer({})", 1, "owners unavailable"),
        (
            "local t=createTimer() t.Interval=-1",
            1,
            "Invalid timer interval",
        ),
    ] {
        let error = fixture(script, "", "")
            .run_lua_for(None, None, &[], ms)
            .unwrap_err()
            .to_string();
        assert!(error.contains(message), "{error}");
    }
    let run = fixture(
        "createTimer(4294967295,function() print(getTickCount()) end)",
        "",
        "",
    )
    .run_lua_for(None, None, &[], u32::MAX)
    .unwrap();
    assert_eq!(run.output, ["4294967295"]);
}
