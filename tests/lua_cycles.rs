use cheat_star::{
    Table,
    lua::{Run, Session},
    scan::MemoryImage,
};
use std::fmt::Write;

fn table(init: &str, root: &str, child: &str, leaf: &str) -> Table {
    let mut xml = String::from("<CheatTable><CheatEntries>");
    for (id, source) in [(1, root), (2, child), (3, leaf)] {
        write!(xml,r#"<CheatEntry><ID>{id}</ID><AssemblerScript><![CDATA[{source}]]></AssemblerScript>
<Hotkeys><Hotkey><ID>0</ID><Keys><Key>112</Key></Keys><Action>Toggle Activation</Action></Hotkey></Hotkeys></CheatEntry>"#).unwrap();
    }
    write!(xml,r#"<CheatEntry><ID>4</ID><VariableType>4 Bytes</VariableType><Address>1100</Address></CheatEntry>
</CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"#).unwrap();
    Table::parse(xml).unwrap()
}

fn run(t: &Table, ms: u32) -> Run {
    t.run_lua_with_options(Session {
        id: Some(1),
        allowed: &[2, 3],
        advance_ms: ms,
        ..Session::default()
    })
    .unwrap()
}

const EMPTY: &str = "{$lua}\nassert(memrec)";
const FAIL: &str = "{$lua}\nerror('unexpected activation')";

#[test]
fn nested_reactivation_has_exact_deadlines_context_and_reverse_cleanup() {
    let t = table(
        "button=createButton(MainForm)",
        r#"[ENABLE]
define(LocalName,#10)
{$lua}
local child=AddressList[1]
child.Active=true
createTimer(3,function()
  child.Active=false
  assert(button.OnClick==nil and child.OnActivate==nil)
  button.doClick()
  assert(memrec.ID==1 and getAddress('LocalName')==10)
end)
createTimer(5,function()
  child.Active=true
  button.doClick()
end)
[DISABLE]
{$lua}
print('root off',getTickCount())"#,
        r#"[ENABLE]
define(LocalName,#20)
{$lua}
generation=(generation or 0)+1
local n=generation
AddressList[2].Active=true
print('child',n,getTickCount())
memrec.OnActivate=function(_,before) if before then error('stale activation') end end
button.OnClick=function() print('click',n,memrec.ID,getAddress('LocalName')) end
createTimer(4,function() print('child tick',n,getTickCount()) end)
[DISABLE]
{$lua}
if generation==1 then AddressList[2].Active=false end
print('child off',generation,getTickCount())"#,
        r#"[ENABLE]
define(LocalName,#30)
{$lua}
local n=generation
print('leaf',n,getTickCount())
local t=createTimer()
t.Interval=2
t.OnTimer=function()
  assert(memrec.ID==3 and getAddress('LocalName')==30)
  print('leaf tick',n,getTickCount())
end
[DISABLE]
{$lua}
print('leaf off',generation,getTickCount())"#,
    );
    let original = t.to_xml().unwrap();
    for _ in 0..2 {
        let run = run(&t, 9);
        assert_eq!(
            run.output,
            [
                "leaf\t1\t0",
                "child\t1\t0",
                "leaf tick\t1\t2",
                "leaf off\t1\t3",
                "child off\t1\t3",
                "leaf\t2\t5",
                "child\t2\t5",
                "click\t2\t2\t20",
                "leaf tick\t2\t7",
                "leaf tick\t2\t9",
                "child tick\t2\t9",
                "root off\t9",
                "child off\t2\t9",
                "leaf off\t2\t9"
            ]
        );
        assert_eq!(run.timers.unwrap().callbacks, 6);
        assert_eq!(run.virtual_ui.unwrap().events, 1);
        let transitions: Vec<_> = run
            .dependencies
            .iter()
            .map(|d| (d.record_id, d.active, d.cleanup))
            .collect();
        assert_eq!(
            transitions,
            [
                (3, true, false),
                (2, true, false),
                (3, false, false),
                (2, false, false),
                (3, true, false),
                (2, true, false),
                (2, false, true),
                (3, false, true)
            ]
        );
    }
    assert_eq!(original, t.to_xml().unwrap());
}

#[test]
fn vetoed_start_releases_registrations_but_preserves_the_parent_callback() {
    let t = table(
        "button=createButton(MainForm)",
        r#"{$lua}
local r=AddressList[1]
local attempts=0
r.OnActivate=function(_,before)
  assert(before)
  attempts=attempts+1
  createTimer(1,function() error('vetoed timer') end)
  createHotkey(function() error('vetoed key') end,VK_F1)
  button.OnClick=function() error('vetoed event') end
  AddressList[2].OnActivate=function() error('vetoed record') end
  return false
end
for i=1,2 do
  assert(not r.setActive(true) and not r.Active)
  assert(button.OnClick==nil and AddressList[2].OnActivate==nil)
  button.click()
  keyDown(VK_F1)
  keyUp(VK_F1)
end
print(attempts)"#,
        FAIL,
        FAIL,
    );
    let r = run(&t, 3);
    assert_eq!(r.output, ["2"]);
    assert!(r.dependencies.is_empty());
    assert_eq!(r.timers.unwrap().callbacks, 0);
    assert_eq!(r.keyboard.unwrap().callbacks, 0);
}

#[test]
fn vetoed_stop_keeps_the_same_cycle_until_a_successful_stop() {
    let t = table(
        "button=createButton(MainForm)",
        r#"{$lua}
local r=AddressList[1]
r.Active=true
assert(not r.setActive(false) and r.Active)
button.click()
keyDown(VK_F2)
createTimer(3,function()
  assert(r.setActive(false))
  assert(not r.Active and r.OnDeactivate==nil and button.OnClick==nil)
  assert(not pcall(function() return timer.Enabled end))
  keyUp(VK_F2)
  keyDown(VK_F2)
end)"#,
        r#"{$lua}
local tries=0
memrec.OnDeactivate=function(_,before)
  if before then tries=tries+1 return tries==2 end
  print('closed')
end
button.OnClick=function() print('button') end
createHotkey(function() print('key') end,VK_F2)
timer=createTimer()
timer.Interval=2
timer.OnTimer=function() print('tick',getTickCount()) end"#,
        EMPTY,
    );
    let r = run(&t, 8);
    assert_eq!(r.output, ["button", "key", "tick\t2", "closed"]);
    assert_eq!(r.timers.unwrap().callbacks, 2);
    assert_eq!(r.keyboard.unwrap().callbacks, 1);
    assert_eq!(r.dependencies.len(), 2);
}

#[test]
fn shared_timer_and_key_survive_but_their_assigned_handlers_expire() {
    let t = table(
        r#"
setGlobalDelayBetweenHotkeyActivation(0)
shared=createTimer()
shared.Interval=2
key=createHotkey(function() error('original') end,VK_A)
"#,
        r#"{$lua}
local r=AddressList[1]
r.Active=true
keyDown(VK_A)
keyUp(VK_A)
createTimer(3,function()
  r.Active=false
  assert(shared.Enabled and shared.OnTimer==nil and key.OnHotkey==nil)
  keyDown(VK_A)
  keyUp(VK_A)
end)
createTimer(5,function()
  r.Active=true
  keyDown(VK_A)
end)"#,
        r#"[ENABLE]
define(LocalName,#42)
{$lua}
generation=(generation or 0)+1
local n=generation
local function report(kind)
  assert(memrec.ID==2 and getAddress('LocalName')==42)
  print(kind,n,getTickCount())
end
key.OnHotkey=function() report('key') end
shared.OnTimer=function() report('timer') end"#,
        EMPTY,
    );
    let r = run(&t, 7);
    assert_eq!(
        r.output,
        ["key\t1\t0", "timer\t1\t2", "key\t2\t5", "timer\t2\t7"]
    );
    assert_eq!(r.timers.unwrap().callbacks, 4);
    assert_eq!(r.keyboard.unwrap().callbacks, 2);
}

#[test]
fn a_new_owner_can_replace_the_same_function_before_the_old_owner_stops() {
    let t = table(
        r#"
button=createButton(MainForm)
shared=createTimer()
shared.Interval=2
function f() print(memrec.ID,getTickCount()) end
"#,
        r#"{$lua}
local a,b=AddressList[1],AddressList[2]
a.Active=true
b.Active=true
a.Active=false
button.click()
createTimer(3,function()
  b.Active=false
  assert(button.OnClick==nil and shared.OnTimer==nil)
end)"#,
        "{$lua}\nbutton.OnClick=f shared.OnTimer=f",
        "{$lua}\nbutton.OnClick=f shared.OnTimer=f",
    );
    let r = run(&t, 5);
    assert_eq!(r.output, ["3\t0", "3\t2"]);
    assert_eq!(r.timers.unwrap().callbacks, 2);
}

#[test]
fn self_reactivation_cannot_attach_old_callbacks_to_a_new_cycle() {
    let t = table(
        "button=createButton(MainForm)",
        "{$lua}\nAddressList[1].Active=true",
        r#"{$lua}
n=(n or 0)+1
local cycle=n
local r=memrec
button.OnClick=function() print('button',cycle) end
createTimer(1,function()
  print('tick',cycle)
  if cycle==1 then
    r.Active=false
    r.Active=true
    assert(not pcall(createTimer,1,function() error('late') end))
    assert(not pcall(createHotkey,print,VK_F4))
    assert(not pcall(function() button.OnClick=print end))
    button.click()
  end
end)"#,
        EMPTY,
    );
    let r = run(&t, 4);
    assert_eq!(r.output, ["tick\t1", "button\t2", "tick\t2"]);
    assert_eq!(r.timers.unwrap().callbacks, 2);
}

#[test]
fn simulated_changes_and_converters_are_bound_to_the_assigning_cycle() {
    let image = MemoryImage::parse(include_bytes!("../examples/tour.json")).unwrap();
    let t = table(
        "",
        r#"{$lua}
local r,v=AddressList[1],AddressList[3]
for i=1,2 do
  r.Active=true
  local c=getCustomType('Cycle')
  assert(c.byteTableToValue({i})==i)
  local base=v.Value
  writeInteger(0x1100,100+i)
  print('value',v.Value)
  r.Active=false
  assert(v.OnValueChanged==nil and getCustomType('Cycle')==nil)
  assert(not pcall(c.byteTableToValue,{i}))
end"#,
        r#"[ENABLE]
define(LocalName,#9)
{$lua}
local v=AddressList[3]
v.OnValueChanged=function(row,old,new)
  assert(row==v and memrec.ID==2 and getAddress('LocalName')==9)
  print(old,new)
end
registerCustomTypeLua('Cycle',1,function(x) return x end,function(x) return x end)"#,
        EMPTY,
    );
    let r = t.run_lua_simulated(Some(1), &image, &[2], 0).unwrap();
    assert_eq!(
        r.output,
        ["100\t101", "value\t101", "101\t102", "value\t102"]
    );
    assert_eq!(r.writes.unwrap().operations, 2);
}

#[test]
fn xml_callbacks_end_on_each_stop_and_initializer_handlers_remain() {
    let t = table(
        r#"
local h=AddressList[1].Hotkey[0]
h.OnHotkey=function() print('pre') end
"#,
        r#"{$lua}
local h=AddressList[1].Hotkey[0]
for i=1,2 do
  h.doHotkey()
  assert(h.OnPostHotkey)
  h.doHotkey()
  assert(h.OnPostHotkey==nil)
end"#,
        r#"{$lua}
n=(n or 0)+1
local id=n
memrec.Hotkey[0].OnPostHotkey=function() print('post',id) end"#,
        EMPTY,
    );
    let r = t
        .run_lua_with_options(Session {
            id: Some(1),
            hotkeys: &[2],
            ..Session::default()
        })
        .unwrap();
    assert_eq!(r.output, ["pre", "post\t1", "pre", "pre", "post\t2", "pre"]);
    assert_eq!(r.keyboard.unwrap().record_actions, 4);
}

#[test]
fn record_installed_global_hooks_expire_after_dispatching_the_stop() {
    let t = table(
        "",
        r#"{$lua}
local child=AddressList[1]
for i=1,2 do
  child.Active=true
  child.Active=false
  assert(onMemRecPreExecute==nil and onMemRecPostExecute==nil)
end
AddressList[2].Active=true"#,
        r#"[ENABLE]
{$lua}
n=(n or 0)+1
local cycle=n
function onMemRecPreExecute(r,want) print('pre',cycle,r.ID,want) end
function onMemRecPostExecute(r,want,ok) assert(ok) print('post',cycle,r.ID,want) end"#,
        EMPTY,
    );
    let r = run(&t, 0);
    assert_eq!(
        r.output,
        [
            "post\t1\t2\ttrue",
            "pre\t1\t2\tfalse",
            "post\t1\t2\tfalse",
            "post\t2\t2\ttrue",
            "pre\t2\t2\tfalse",
            "post\t2\t2\tfalse"
        ]
    );
}

#[test]
fn early_destruction_and_deleted_callback_targets_are_safe_to_release() {
    let t = table(
        "",
        r#"{$lua}
local r=AddressList[1]
for i=1,8 do r.Active=true r.Active=false end"#,
        r#"{$lua}
local form=createForm(false)
local t=createTimer(form)
t.Interval=1
t.OnTimer=function() error('late timer') end
local b=createButton(form)
b.OnClick=print
local row=AddressList.createMemoryRecord()
row.OnValueChanged=print
row.delete()
form.destroy()
local key=createHotkey(print,VK_D)
key.destroy()
"#,
        EMPTY,
    );
    let r = run(&t, 2);
    assert!(r.output.is_empty());
    assert_eq!(r.timers.unwrap().callbacks, 0);
    assert_eq!(r.dependencies.len(), 16);
    assert_eq!(r.keyboard.unwrap().created, 8);
}
