use cheat_star::{
    Table,
    lua::{Responses, Run},
};

fn table(script: &str) -> Table {
    Table::parse(format!(
        "<CheatTable><LuaScript><![CDATA[{script}]]></LuaScript></CheatTable>"
    ))
    .unwrap()
}

fn replay(script: &str, events: &str, duration: u32) -> anyhow::Result<Run> {
    let responses = Responses::parse(events.as_bytes())?;
    table(script).run_lua_session(None, None, &[], duration, false, Some(&responses))
}

#[test]
fn replay_uses_post_init_time_and_keyboard_wins_ties() {
    let script = r#"
assert(not isKeyPressed(VK_F5))
sleep(20)
createTimer(10, function() print("timer",getTickCount(),isKeyPressed(VK_F5)) end)
local hot
hot=CreateHotkey(function(sender)
  assert(sender==hot and memrec==nil and isKeyPressed(VK_CONTROL))
  print("chord",getTickCount())
  processMessages()
end,{VK_CONTROL,VK_F5})
createTimer(12,function() print("released",isKeyPressed(VK_F5)) end)
"#;
    let input = r#"{"keys":[
      {"at_ms":10,"key":17,"down":true},
      {"at_ms":10,"key":116,"down":true},
      {"at_ms":10,"key":116,"down":true},
      {"at_ms":12,"key":116,"down":false}
    ]}"#;
    for _ in 0..2 {
        let run = replay(script, input, 12).unwrap();
        assert_eq!(
            run.output,
            ["chord\t30", "timer\t30\ttrue", "released\tfalse"]
        );
        let keys = run.keyboard.unwrap();
        assert_eq!(
            (
                keys.created,
                keys.transitions,
                keys.callbacks,
                keys.suppressed
            ),
            (1, 3, 1, 0)
        );
        assert_eq!(run.timers.unwrap().callbacks, 2);
    }
}

#[test]
fn callbacks_can_rebind_destroy_and_enqueue_without_recursion() {
    let run = replay(
        r#"
local second
function named(h)
  print("first")
  second:destroy()
  second.destroy()
  h:setKeys(VK_NUMPAD1)
  local copy=h.getKeys()
  assert(copy[1]==97)
  copy[1]=0
  h.onHotkey=function(self) print("changed") self.destroy() end
  assert(h:getOnHotkey()==h.OnHotkey)
  h.DelayBetweenActivate=1
  sleep(1)
  createHotkey(function() error("too early") end,VK_A)
  keyDown(VK_NUMPAD1)
  assert(not isKeyPressed(VK_NUMPAD1))
end
createHotkey("named",VK_A)
second=createHotkey(function() error("stale") end,VK_A)
createHotkey(function() print("third") end,VK_A)
keyDown(VK_A)
assert(isKeyPressed(VK_NUMPAD1))
assert(not pcall(function() second.setKeys(1) end))
"#,
        "{}",
        0,
    )
    .unwrap();
    assert_eq!(run.output, ["first", "third", "changed"]);
    assert_eq!(run.keyboard.unwrap().created, 4);
}

#[test]
fn delays_count_only_new_matching_edges() {
    let run = replay(
        r#"
setGlobalDelayBetweenHotkeyActivation(50)
local h=createHotkey(function() print('local',getTickCount()) end,VK_SHIFT,VK_2)
h.DelayBetweenActivate=25
local g=createHotkey(function() end,VK_2)
g:setOnHotkey(function() print('global',getTickCount()) end)
keyDown(VK_SHIFT)
for i=1,3 do
  keyDown(VK_2)
  keyDown(VK_2)
  keyDown(VK_B)
  keyUp(VK_2)
  sleep(25)
end
"#,
        "{}",
        0,
    )
    .unwrap();
    assert_eq!(
        run.output,
        [
            "local\t0",
            "global\t0",
            "local\t25",
            "local\t50",
            "global\t50"
        ]
    );
    let keys = run.keyboard.unwrap();
    assert_eq!((keys.callbacks, keys.suppressed), (5, 1));
}

#[test]
fn explicit_pump_only_fires_ready_timers_and_never_reenters() {
    let run = replay(
        r#"
createTimer(3,function()
  print('one')
  processMessages()
  print('two')
end)
createTimer(3,function() print('three') end)
createTimer(4,function() error('future') end)
sleep(3)
processMessages()
assert(getTickCount()==3)
print('setup')
createHotkey(function() print('zero') end,VK_F1)
"#,
        r#"{"keys":[{"at_ms":0,"key":112,"down":true}]}"#,
        0,
    )
    .unwrap();
    assert_eq!(run.output, ["one", "two", "three", "setup", "zero"]);
    assert_eq!(run.timers.unwrap().callbacks, 2);
}

#[test]
fn activation_context_is_restored_and_bindings_expire_with_record() {
    let t = Table::parse(
        r#"<CheatTable><CheatEntries>
<CheatEntry><ID>1</ID><AssemblerScript><![CDATA[[ENABLE]
define(LocalName,#10)
{$lua}
local child=getMemoryRecordByID(2)
createHotkey(function()
  assert(memrec.ID==1 and getAddress('LocalName')==10)
  child.Active=true
  assert(memrec.ID==1 and getAddress('LocalName')==10)
end,VK_F1)
createTimer(5,function() child.Active=false end)
[DISABLE]
{$lua}
assert(not childActive)
print('end')
]]></AssemblerScript></CheatEntry>
<CheatEntry><ID>2</ID><AssemblerScript><![CDATA[[ENABLE]
define(LocalName,#20)
{$lua}
childActive=true
createHotkey(function()
  assert(memrec.ID==2 and memrec.Active and getAddress('LocalName')==20)
  print('child',getTickCount())
end,VK_F2)
[DISABLE]
{$lua}
childActive=false
]]></AssemblerScript></CheatEntry>
</CheatEntries></CheatTable>"#
            .to_string(),
    )
    .unwrap();
    let responses = Responses::parse(
        br#"{"keys":[
       {"at_ms":0,"key":112,"down":true},
       {"at_ms":1,"key":113,"down":true},
       {"at_ms":2,"key":113,"down":false},
       {"at_ms":120,"key":113,"down":true}
    ]}"#,
    )
    .unwrap();
    let run = |ids: &[u32]| t.run_lua_session(Some(1), None, ids, 120, false, Some(&responses));
    let err = run(&[]).unwrap_err().to_string();
    assert!(
        err.contains("not an allowed") && err.contains("Hotkey #1 at 0 ms"),
        "{err}"
    );
    let result = run(&[2]).unwrap();
    assert_eq!(result.output, ["child\t1", "end"]);
    assert_eq!(result.dependencies[0].caller_id, Some(1));
    assert_eq!(result.keyboard.unwrap().callbacks, 2);
}

#[test]
fn invalid_replays_fail_before_script_execution() {
    for s in [
        r#"{"keys":[{"at_ms":0,"key":0,"down":true}]}"#,
        r#"{"keys":[{"at_ms":0,"key":256,"down":true}]}"#,
        r#"{"keys":[{"at_ms":0,"key":1,"down":1}]}"#,
        r#"{"keys":[{"at_ms":0,"key":1,"down":true,"other":0}]}"#,
        r#"{"keys":[{"at_ms":1,"key":1,"down":true},{"at_ms":0,"key":1,"down":false}]}"#,
    ] {
        assert!(Responses::parse(s.as_bytes()).is_err());
    }
    let event = r#"{"at_ms":1,"key":255,"down":true}"#;
    let too_many = format!(r#"{{"keys":[{}]}}"#, vec![event; 4097].join(","));
    assert!(Responses::parse(too_many.as_bytes()).is_err());
    let err = replay("error('ran')", &format!(r#"{{"keys":[{event}]}}"#), 0).unwrap_err();
    assert!(err.to_string().contains("--advance-ms"));
}

#[test]
fn errors_and_resource_limits_are_visible() {
    for (script, reason) in [
        ("createHotkey(print,1,2,3,4,5,6)", "1 to 5"),
        ("createHotkey(print,{1,1})", "Duplicate"),
        ("keyDown(-1)", "Invalid virtual key"),
        ("for i=1,257 do createHotkey(print,1) end", "creation limit"),
        ("for i=1,4097 do keyUp(1) end", "event limit"),
        (
            "createHotkey(function() error('oops') end,1) pcall(keyDown,1)",
            "Hotkey #1",
        ),
        (
            "createTimer(1,function() error('oops') end) sleep(1) pcall(processMessages)",
            "Timer #1",
        ),
    ] {
        let error = replay(script, "{}", 0).unwrap_err().to_string();
        assert!(error.contains(reason), "{error}");
    }
    assert!(
        replay("assert(not isKeyPressed(1))", "{}", 0)
            .unwrap()
            .keyboard
            .is_none()
    );
}

#[test]
fn record_keys_are_read_only_metadata_and_keep_their_xml_order() {
    let source = r#"<CheatTable><CheatEntries>
<CheatEntry><ID>41</ID><VariableType>4 Bytes</VariableType><Address>10</Address>
<Hotkeys>
<Hotkey><ID>7</ID><Action>Activate</Action><Keys><Key>17</Key><Key>112</Key></Keys></Hotkey>
<Hotkey><ID>2</ID><Action>Set Value</Action><Keys><Key>999</Key><Key>97</Key></Keys><Value>42</Value></Hotkey>
</Hotkeys></CheatEntry></CheatEntries><LuaScript><![CDATA[
local r=getMemoryRecordByID(41)
assert(r.HotkeyCount==2 and #r.Hotkey==2 and r.Hotkey[2]==nil)
local first=r:getHotkey(0)
assert(first==r.getHotkeyByID(7) and first.Owner==r and first.action==3)
assert(r.Hotkey[1].Value=='42' and #r.Hotkey[1].Keys==0)
assert(not pcall(function() first.ID=1 end))
first.Keys[1]=0
local copy=r.duplicate(false)
assert(copy.Hotkey[0].Owner==copy and copy.Hotkey[0].Keys[1]==VK_CONTROL)
createHotkey(function() print('triggered') end,VK_CONTROL,VK_F1)
for i=0,r.HotkeyCount-1 do
  for j=1,#r.Hotkey[i].Keys do keyDown(r.Hotkey[i].Keys[j]) end
end
assert(not r.Active)
]]></LuaScript></CheatTable>"#;
    let run = Table::parse(source.to_string())
        .unwrap()
        .run_lua_for(None, None, &[], 0)
        .unwrap();
    assert_eq!(run.output, ["triggered"]);
    assert!(run.dependencies.is_empty());
}
