//! Step 11 live regression tests for `PersistentLiveLua`, real-time timers,
//! interactive UI/clipboard bridge with timeout suspension, and lifecycle cleanup.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use cheat_star::{
    Table,
    lua::{FnUiBridge, PersistentLiveLua, UiAnswer, UiPrompt, ui_channel},
    scan::{Process, Session, WatchAccess, WritePolicy},
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    thread,
    time::{Duration, Instant},
};

struct Target {
    child: Child,
    output: BufReader<ChildStdout>,
    fields: BTreeMap<String, u64>,
}

impl Target {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_cheat-star-fixture"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut target = Self {
            child,
            output,
            fields: BTreeMap::new(),
        };
        let hello: Value = serde_json::from_str(&target.line()).unwrap();
        for (field, raw) in hello["fields"].as_object().unwrap() {
            let addr =
                u64::from_str_radix(raw.as_str().unwrap().strip_prefix("0x").unwrap(), 16).unwrap();
            target.fields.insert(field.clone(), addr);
        }
        target
    }

    fn attach_writable(&self) -> Arc<Session> {
        Arc::new(
            Process::list()
                .unwrap()
                .into_iter()
                .find(|p| p.pid == self.child.id())
                .expect("fixture missing from /proc")
                .attach_writable_with_policy(WritePolicy::CodePatch)
                .unwrap(),
        )
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        assert_ne!(
            self.output.read_line(&mut line).unwrap(),
            0,
            "unexpected EOF"
        );
        line.trim_end().into()
    }

    fn send(&mut self, request: &str) -> String {
        writeln!(self.child.stdin.as_mut().unwrap(), "{request}").unwrap();
        self.line()
    }

    fn ok(&mut self, request: &str) {
        assert_eq!(self.send(request), "OK", "{request}");
    }

    fn read_score(&mut self) -> i32 {
        self.send("READ score").parse().unwrap()
    }

    fn quit(mut self) {
        self.ok("QUIT");
        assert!(self.child.wait().unwrap().success());
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

#[test]
fn persistent_vm_preserves_globals_functions_and_address_list_across_scripts() {
    let mut target = Target::start();
    let score = target.fields["score"];
    target.ok("SET score 10");
    let session = target.attach_writable();

    let table = Table::parse(format!(
        r#"<CheatTable CheatEngineTableVersion="45">
  <LuaScript><![CDATA[
INIT_RUNS = (INIT_RUNS or 0) + 1
function formatResult(n) return 'val=' .. tostring(n) end
print('init', INIT_RUNS)
]]></LuaScript>
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Script A"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
assert(INIT_RUNS == 1, 'initializer must run exactly once')
S = {{ n = 1 }}
function bump(x)
  S.n = S.n + x
  return S.n
end
registerSymbol('score_sym', 0x{score:X})
print('A enabled', formatResult(S.n))
[DISABLE]
assert(INIT_RUNS == 1)
assert(type(S) == 'table', 'S lost before Script A disable')
assert(S.n == 42, 'expected S.n == 42, got ' .. tostring(S.n))
writeInteger('score_sym', S.n)
unregisterSymbol('score_sym')
print('A disabled', formatResult(S.n))
]]></AssemblerScript>
    </CheatEntry>
    <CheatEntry>
      <ID>2</ID>
      <Description>"Script B"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
assert(type(S) == 'table', 'S missing in Script B')
local recA = getAddressList().getMemoryRecordByID(1)
assert(recA ~= nil and recA.Active == true, 'Script A must remain Active in AddressList')
local got = bump(41)
assert(got == 42)
assert(getAddress('score_sym') == 0x{score:X})
print('B enabled', formatResult(got))
[DISABLE]
print('B disabled')
]]></AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
    ))
    .unwrap();

    let vm = PersistentLiveLua::start(
        table,
        session,
        WritePolicy::CodePatch,
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    assert_eq!(vm.init_output(), &["init\t1"]);

    let empty = BTreeMap::new();
    let step_a = vm.execute_entry(0, true, &empty).unwrap();
    assert!(step_a.error.is_none(), "{:?}", step_a.error);
    assert_eq!(step_a.output, vec!["A enabled\tval=1"]);
    assert_eq!(step_a.symbols.get("score_sym"), Some(&score));

    let step_b = vm.execute_entry(1, true, &empty).unwrap();
    assert!(step_b.error.is_none(), "{:?}", step_b.error);
    assert_eq!(step_b.output, vec!["B enabled\tval=42"]);

    let step_a_off = vm.execute_entry(0, false, &empty).unwrap();
    assert!(step_a_off.error.is_none(), "{:?}", step_a_off.error);
    assert_eq!(step_a_off.output, vec!["A disabled\tval=42"]);
    assert!(!step_a_off.symbols.contains_key("score_sym"));
    assert_eq!(target.read_score(), 42);

    drop(vm);
    target.quit();
}

#[test]
fn persistent_vm_real_time_timers_and_error_recovery() {
    let mut target = Target::start();
    let score = target.fields["score"];
    target.ok("SET score 100");
    let session = target.attach_writable();

    let table = Table::parse(format!(
        r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Score Ticker"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
ticker = createTimer()
ticker.Interval = 25
ticker.OnTimer = function()
  local cur = readInteger(0x{score:X})
  writeInteger(0x{score:X}, cur + 1)
end
[DISABLE]
if ticker then
  ticker.destroy()
  ticker = nil
end
]]></AssemblerScript>
    </CheatEntry>
    <CheatEntry>
      <ID>2</ID>
      <Description>"Failing Timer"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
badTimer = createTimer()
badTimer.Interval = 15
badTimer.OnTimer = function()
  error('timer boom')
end
[DISABLE]
if badTimer then
  badTimer.destroy()
  badTimer = nil
end
]]></AssemblerScript>
    </CheatEntry>
    <CheatEntry>
      <ID>3</ID>
      <Description>"Post Error Write"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
writeInteger(0x{score:X}, 999)
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
    ))
    .unwrap();

    let vm = PersistentLiveLua::start(
        table,
        session,
        WritePolicy::CodePatch,
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    assert!(!vm.has_active_timers());

    let empty = BTreeMap::new();
    let en = vm.execute_entry(0, true, &empty).unwrap();
    assert!(en.error.is_none(), "{:?}", en.error);
    assert!(vm.has_active_timers());
    assert_eq!(en.active_timers, 1);

    let start = Instant::now();
    let mut total_fired = 0usize;
    while start.elapsed() < Duration::from_millis(160) {
        thread::sleep(Duration::from_millis(20));
        let pulse = vm.pulse_timers().unwrap();
        assert!(pulse.errors.is_empty(), "{:?}", pulse.errors);
        total_fired += pulse.fired;
    }
    let after_ticks = target.read_score();
    assert!(
        after_ticks >= 102 && total_fired >= 2,
        "expected SCORE >= 102 and >= 2 ticks, got score={after_ticks}, ticks={total_fired}"
    );

    // Disable ticker -> SCORE must stop changing and active_timers drops to 0.
    let dis = vm.execute_entry(0, false, &empty).unwrap();
    assert!(dis.error.is_none(), "{:?}", dis.error);
    assert!(!vm.has_active_timers());
    assert_eq!(dis.active_timers, 0);
    let stopped_score = target.read_score();
    thread::sleep(Duration::from_millis(60));
    let idle_pulse = vm.pulse_timers().unwrap();
    assert_eq!(idle_pulse.fired, 0);
    assert_eq!(target.read_score(), stopped_score);

    // Timer callback error must be reported cleanly, disable the failing timer, and keep VM usable.
    let en_bad = vm.execute_entry(1, true, &empty).unwrap();
    assert!(en_bad.error.is_none(), "{:?}", en_bad.error);
    assert!(vm.has_active_timers());
    thread::sleep(Duration::from_millis(35));
    let err_pulse = vm.pulse_timers().unwrap();
    assert!(
        err_pulse.errors.iter().any(|e| e.contains("timer boom")),
        "expected timer boom error, got {:?}",
        err_pulse.errors
    );
    assert!(
        !vm.has_active_timers(),
        "failing timer must be auto-disabled"
    );

    // VM must remain healthy and execute subsequent scripts cleanly!
    let post = vm.execute_entry(2, true, &empty).unwrap();
    assert!(post.error.is_none(), "{:?}", post.error);
    assert_eq!(target.read_score(), 999);

    drop(vm);
    target.quit();
}

#[test]
fn persistent_vm_ui_bridge_dialogs_clipboard_and_timeout_pause() {
    let mut target = Target::start();
    let score = target.fields["score"];
    target.ok("SET score 0");
    let session = target.attach_writable();

    let table = Table::parse(format!(
        r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Interactive Script"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
local val = inputQuery('Score Title', 'Enter score:', '100')
assert(val == '4242', 'expected 4242, got ' .. tostring(val))
assert(inputQuery('Cancel Title', 'Cancel me:', 'x') == nil)

local sl = createStringList()
sl.add('Alpha')
sl.add('Beta')
sl.add('Gamma')
local idx, label = showSelectionList('Pick Mode', 'Choose:', sl)
assert(idx == 1 and label == 'Beta', 'got ' .. tostring(idx) .. ',' .. tostring(label))
local cidx, clabel = showSelectionList('Pick Cancel', 'Cancel:', sl)
assert(cidx == -1 and clabel == '')

local r1 = messageDialog('Confirm Title', 'Apply value?', mtConfirmation, mbYes, mbNo)
assert(r1 == mrYes, 'expected mrYes, got ' .. tostring(r1))
local r2 = messageDialog('Confirm Cancel', 'Cancel?', mtConfirmation, mbYes, mbNo)
assert(r2 == mrNo, 'expected mrNo on cancel, got ' .. tostring(r2))

writeToClipboard('clip:' .. val .. ':' .. label)
assert(readFromClipboard() == 'clip:4242:Beta')
writeInteger(0x{score:X}, tonumber(val))
print('ui-ok', readFromClipboard())
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
    ))
    .unwrap();

    let clip = Arc::new(Mutex::new(String::new()));
    let input_calls = Arc::new(AtomicUsize::new(0));
    let sel_calls = Arc::new(AtomicUsize::new(0));
    let msg_calls = Arc::new(AtomicUsize::new(0));

    let clip_c = Arc::clone(&clip);
    let input_c = Arc::clone(&input_calls);
    let sel_c = Arc::clone(&sel_calls);
    let msg_c = Arc::clone(&msg_calls);

    let bridge = Arc::new(FnUiBridge(move |prompt| match prompt {
        UiPrompt::InputQuery {
            caption,
            prompt,
            default_value,
        } => {
            let n = input_c.fetch_add(1, SeqCst);
            if n == 0 {
                assert_eq!(caption, "Score Title");
                assert_eq!(prompt, "Enter score:");
                assert_eq!(default_value, "100");
                // Deliberately exceed the 150ms Lua timeout to verify deadline pause!
                thread::sleep(Duration::from_millis(260));
                Some(UiAnswer::Input(Some("4242".into())))
            } else {
                Some(UiAnswer::Input(None))
            }
        }
        UiPrompt::SelectionList {
            title,
            caption,
            items,
        } => {
            let n = sel_c.fetch_add(1, SeqCst);
            if n == 0 {
                assert_eq!(title, "Pick Mode");
                assert_eq!(caption, "Choose:");
                assert_eq!(items, vec!["Alpha", "Beta", "Gamma"]);
                Some(UiAnswer::Selection(Some(1)))
            } else {
                Some(UiAnswer::Selection(None))
            }
        }
        UiPrompt::MessageDialog {
            title,
            message,
            buttons,
            ..
        } => {
            let n = msg_c.fetch_add(1, SeqCst);
            if n == 0 {
                assert_eq!(title, "Confirm Title");
                assert_eq!(message, "Apply value?");
                assert_eq!(buttons, vec!["yes", "no"]);
                Some(UiAnswer::Message(Some("yes".into())))
            } else {
                Some(UiAnswer::Message(None))
            }
        }
        UiPrompt::WriteClipboard(text) => {
            *clip_c.lock().unwrap() = text;
            Some(UiAnswer::Ack)
        }
        UiPrompt::ReadClipboard => Some(UiAnswer::Clipboard(clip_c.lock().unwrap().clone())),
    }));

    // Deliberately short 150ms timeout; inputQuery sleeps 260ms so timeout MUST pause.
    let vm = PersistentLiveLua::start(
        table,
        session,
        WritePolicy::CodePatch,
        Duration::from_millis(150),
        Some(bridge),
    )
    .unwrap();

    let step = vm.execute_entry(0, true, &BTreeMap::new()).unwrap();
    assert!(step.error.is_none(), "{:?}", step.error);
    assert_eq!(step.output, vec!["ui-ok\tclip:4242:Beta"]);
    assert_eq!(target.read_score(), 4242);
    assert_eq!(clip.lock().unwrap().as_str(), "clip:4242:Beta");

    drop(vm);
    target.quit();
}

#[test]
fn persistent_vm_shutdown_unpauses_detaches_watchpoints_and_fresh_vm_is_clean() {
    let mut target = Target::start();
    let score = target.fields["score"];
    target.ok("SET score 50");
    let session = target.attach_writable();

    let xml = format!(
        r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Pause And Watch"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
S = {{ dirty = true }}
assert(debug_setBreakpoint(0x{score:X}, 4, bptWrite))
local list = debug_getBreakpointList()
assert(#list == 1 and list[1] == 0x{score:X})
assert(pause())
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
    <CheatEntry>
      <ID>2</ID>
      <Description>"Check Clean"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
assert(S == nil, 'fresh VM must have clean globals')
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
    <CheatEntry>
      <ID>3</ID>
      <Description>"Blocking Dialog"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
inputQuery('Blocked', 'Waiting...', '')
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
    );
    let table = Table::parse(xml).unwrap();

    // 1. Pause target + arm hardware watchpoint, then shut down VM.
    let vm1 = PersistentLiveLua::start(
        table.clone(),
        Arc::clone(&session),
        WritePolicy::CodePatch,
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    let step1 = vm1.execute_entry(0, true, &BTreeMap::new()).unwrap();
    assert!(step1.error.is_none(), "{:?}", step1.error);
    vm1.shutdown();
    drop(vm1);

    // 2. Target must be resumed (unpaused) and ptrace watchpoint detached!
    target.ok("SET score 77");
    assert_eq!(target.read_score(), 77);
    let mut watcher = session
        .watch_access(score, WatchAccess::Write, 4)
        .expect("ptrace watchpoint must be detached after PersistentLiveLua shutdown");
    watcher.stop().unwrap();

    // 3. Starting a fresh PersistentLiveLua starts with clean globals (S == nil)
    //    and unblocks any pending UiChannelBridge prompt cleanly on Drop!
    let (bridge, ui_rx) = ui_channel(None);
    let vm2 = Arc::new(
        PersistentLiveLua::start(
            table,
            session,
            WritePolicy::CodePatch,
            Duration::from_secs(5),
            Some(Arc::new(bridge)),
        )
        .unwrap(),
    );
    let check_clean = vm2.execute_entry(1, true, &BTreeMap::new()).unwrap();
    assert!(check_clean.error.is_none(), "{:?}", check_clean.error);

    let rx = vm2
        .submit_execute_entry(2, true, BTreeMap::new(), None)
        .unwrap();
    let pending_req = ui_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("expected InputQuery prompt");
    assert!(matches!(pending_req.prompt, UiPrompt::InputQuery { .. }));

    // Shutdown while the dialog request is STILL held open must unblock immediately with zero deadlock!
    let t0 = Instant::now();
    vm2.shutdown();
    assert!(
        t0.elapsed() < Duration::from_secs(1),
        "shutdown hung while dialog was open"
    );
    let _ = rx.recv_timeout(Duration::from_millis(200));
    drop(pending_req);
    drop(vm2);

    target.quit();
}

#[test]
fn pause_error_timeout_auto_resumes_and_cleans_leaked_enable_timer_and_recovers() {
    let mut target = Target::start();
    let score = target.fields["score"];
    target.ok("SET score 10");
    let session = target.attach_writable();

    let table = Table::parse(format!(
        r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Pause Then Error"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
assert(pause())
leaked = createTimer()
leaked.Interval = 15
leaked.OnTimer = function()
  writeInteger(0x{score:X}, 7777)
end
error('boom after pause')
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
    <CheatEntry>
      <ID>2</ID>
      <Description>"Loop Timeout With Timer"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
leaked2 = createTimer()
leaked2.Interval = 15
leaked2.OnTimer = function()
  writeInteger(0x{score:X}, 8888)
end
while true do end
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
    <CheatEntry>
      <ID>3</ID>
      <Description>"Healthy Recovery"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
writeInteger(0x{score:X}, 123)
good = createTimer()
good.Interval = 20
good.OnTimer = function()
  writeInteger(0x{score:X}, readInteger(0x{score:X}) + 1)
  registerSymbol('timer_sym', 0x{score:X})
end
[DISABLE]
if good then good.destroy(); good = nil end
]]></AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
    ))
    .unwrap();

    let vm = PersistentLiveLua::start(
        table,
        session,
        WritePolicy::CodePatch,
        Duration::from_millis(120),
        None,
    )
    .unwrap();

    // 1. pause() + Lua error auto-resumes target AND cleans up leaked timer!
    let r1 = vm.execute_entry(0, true, &BTreeMap::new()).unwrap();
    assert!(
        r1.error
            .as_deref()
            .is_some_and(|e| e.contains("boom after pause")),
        "{:?}",
        r1.error
    );
    assert!(
        !vm.has_active_timers(),
        "failed [ENABLE] must destroy its timers"
    );
    // Child responds immediately (proving unpause() ran on error!).
    assert_eq!(target.read_score(), 10);

    // 2. Instruction/wall-time timeout in [ENABLE] must clean up timer and NOT wedge VM/busy!
    let r2 = vm.execute_entry(1, true, &BTreeMap::new()).unwrap();
    assert!(r2.error.is_some(), "infinite loop must fail");
    assert!(
        !vm.has_active_timers(),
        "timed-out [ENABLE] must destroy its timers"
    );

    // 3. VM must remain completely usable for both subsequent scripts AND real-time timers!
    let r3 = vm.execute_entry(2, true, &BTreeMap::new()).unwrap();
    assert!(r3.error.is_none(), "{:?}", r3.error);
    assert!(vm.has_active_timers());
    thread::sleep(Duration::from_millis(45));
    let pulse = vm.pulse_timers().unwrap();
    assert!(pulse.errors.is_empty(), "{:?}", pulse.errors);
    assert!(
        pulse.fired >= 1,
        "healthy timer must still fire after recovery"
    );
    assert_eq!(
        pulse.symbols.as_ref().and_then(|s| s.get("timer_sym")),
        Some(&score)
    );
    assert!(target.read_score() >= 124);

    let r3_off = vm.execute_entry(2, false, &BTreeMap::new()).unwrap();
    assert!(r3_off.error.is_none(), "{:?}", r3_off.error);
    assert!(!vm.has_active_timers());

    drop(vm);
    target.quit();
}

#[test]
fn persistent_vm_auto_assemble_disable_info_saved_in_lua_global() {
    let target = Target::start();
    let session = target.attach_writable();

    let table = Table::parse(
        r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Lua AutoAssemble With DisableInfo"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{$lua}
[ENABLE]
local ok, info = autoAssemble([[
alloc(mycave, 64)
registersymbol(mycave)
mycave:
dd #1234
]])
assert(ok and type(info) == 'table', 'autoAssemble enable failed: ' .. tostring(info))
SAVED_INFO = info
assert(readInteger('mycave') == 1234)
[DISABLE]
assert(type(SAVED_INFO) == 'table', 'SAVED_INFO lost between ENABLE and DISABLE')
local ok, err = autoAssemble([[
unregistersymbol(*)
dealloc(mycave)
]], SAVED_INFO)
assert(ok, 'autoAssemble disable failed: ' .. tostring(err))
SAVED_INFO = nil
assert(getAddressSafe('mycave') == nil)
]]></AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
            .into(),
    )
    .unwrap();

    let vm = PersistentLiveLua::start(
        table,
        Arc::clone(&session),
        WritePolicy::CodePatch,
        Duration::from_secs(5),
        None,
    )
    .unwrap();

    let en = vm.execute_entry(0, true, &BTreeMap::new()).unwrap();
    assert!(en.error.is_none(), "{:?}", en.error);
    assert!(en.symbols.contains_key("mycave"));
    assert!(session.named_allocation("mycave").is_some());

    let dis = vm.execute_entry(0, false, &BTreeMap::new()).unwrap();
    assert!(dis.error.is_none(), "{:?}", dis.error);
    assert!(!dis.symbols.contains_key("mycave"));
    assert!(session.named_allocation("mycave").is_none());

    drop(vm);
    target.quit();
}

#[test]
fn shutdown_cancels_live_sleep_tight_loop_and_startup_promptly() {
    use std::sync::atomic::AtomicBool;

    let target = Target::start();
    let session = target.attach_writable();

    let table = Table::parse(
        r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Long Sleep"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{$lua}
[ENABLE]
sleep(3000)
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
    <CheatEntry>
      <ID>2</ID>
      <Description>"Tight Loop"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{$lua}
[ENABLE]
while true do end
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
            .into(),
    )
    .unwrap();

    // 1. Cancel live sleep(3000) promptly.
    let vm1 = PersistentLiveLua::start(
        table.clone(),
        Arc::clone(&session),
        WritePolicy::CodePatch,
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    let rx1 = vm1
        .submit_execute_entry(0, true, BTreeMap::new(), None)
        .unwrap();
    thread::sleep(Duration::from_millis(30));
    let t0 = Instant::now();
    vm1.shutdown();
    assert!(
        t0.elapsed() < Duration::from_millis(300),
        "shutdown blocked on sleep(3000): {:?}",
        t0.elapsed()
    );
    let _ = rx1.recv_timeout(Duration::from_millis(100));

    // 2. Cancel tight loop promptly.
    let vm2 = PersistentLiveLua::start(
        table,
        Arc::clone(&session),
        WritePolicy::CodePatch,
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    let rx2 = vm2
        .submit_execute_entry(1, true, BTreeMap::new(), None)
        .unwrap();
    thread::sleep(Duration::from_millis(20));
    let t1 = Instant::now();
    vm2.shutdown();
    assert!(
        t1.elapsed() < Duration::from_millis(300),
        "shutdown blocked on tight loop: {:?}",
        t1.elapsed()
    );
    let _ = rx2.recv_timeout(Duration::from_millis(100));

    // 3. Cancel <LuaScript> startup sleep(3000) via external cancel flag!
    let slow_init_table = Table::parse(
        r#"<CheatTable CheatEngineTableVersion="45">
  <LuaScript><![CDATA[sleep(3000)]]></LuaScript>
</CheatTable>"#
            .into(),
    )
    .unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_bg = Arc::clone(&cancel);
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(35));
        cancel_bg.store(true, SeqCst);
    });
    let t2 = Instant::now();
    let res = PersistentLiveLua::start_cancellable(
        slow_init_table,
        session,
        WritePolicy::CodePatch,
        Duration::from_secs(5),
        None,
        Some(cancel),
    );
    canceller.join().unwrap();
    assert!(res.is_err(), "cancelled startup must fail");
    assert!(
        t2.elapsed() < Duration::from_millis(350),
        "start_cancellable blocked on sleep(3000): {:?}",
        t2.elapsed()
    );

    target.quit();
}

#[test]
fn clipboard_loop_cannot_bypass_watchdog_timeout() {
    let target = Target::start();
    let session = target.attach_writable();

    let table = Table::parse(
        r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Clipboard Loop"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{$lua}
[ENABLE]
for i = 1, 40 do
  readFromClipboard()
end
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
            .into(),
    )
    .unwrap();

    let bridge = Arc::new(FnUiBridge(|prompt| match prompt {
        UiPrompt::ReadClipboard => {
            thread::sleep(Duration::from_millis(20));
            Some(UiAnswer::Clipboard(String::new()))
        }
        UiPrompt::WriteClipboard(_) => Some(UiAnswer::Ack),
        _ => None,
    }));

    let vm = PersistentLiveLua::start(
        table,
        session,
        WritePolicy::CodePatch,
        Duration::from_millis(100),
        Some(bridge),
    )
    .unwrap();

    let step = vm.execute_entry(0, true, &BTreeMap::new()).unwrap();
    assert!(
        step.error
            .as_deref()
            .is_some_and(|e| e.contains("wall time")),
        "clipboard loop must hit wall-time limit, got {:?}",
        step.error
    );

    drop(vm);
    target.quit();
}

mod lifecycle {
    use super::*;
    use cheat_star::scan::Launched;
    use std::sync::atomic::AtomicBool;

    fn scripts(init: &str, entries: &[(&str, &str)]) -> Table {
        let mut xml =
            format!("<CheatTable><LuaScript><![CDATA[{init}]]></LuaScript><CheatEntries>");
        for (i, (on, off)) in entries.iter().enumerate() {
            let id = i + 1;
            xml.push_str(&format!(
                r#"<CheatEntry><ID>{id}</ID>
<Description>"Entry {id}"</Description><VariableType>Auto Assembler Script</VariableType>
<AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
{on}
[DISABLE]
{off}
]]></AssemblerScript></CheatEntry>"#
            ));
        }
        xml.push_str("</CheatEntries></CheatTable>");
        Table::parse(xml).unwrap()
    }

    fn start(table: Table) -> (Launched, PersistentLiveLua) {
        let child = Launched::spawn(Command::new("sleep").arg("15")).unwrap();
        let vm = PersistentLiveLua::start(
            table,
            Arc::new(child.attach().unwrap()),
            WritePolicy::PrivateData,
            Duration::from_secs(2),
            None,
        )
        .unwrap();
        (child, vm)
    }

    fn toggle(vm: &PersistentLiveLua, index: usize, enable: bool) -> Vec<String> {
        let report = vm.execute_entry(index, enable, &BTreeMap::new()).unwrap();
        assert_eq!(report.error, None);
        report.output
    }

    #[test]
    fn stale_timer_cannot_release_another_records_slot() {
        let (_child, vm) = start(scripts(
            "",
            &[
                ("old=createTimer(5,function() print('old') end)", ""),
                (
                    "createTimer(5,function() print('new') end); assert(not pcall(function() old.Enabled=false end)); old.destroy()",
                    "",
                ),
            ],
        ));
        toggle(&vm, 0, true);
        thread::sleep(Duration::from_millis(25));
        assert_eq!(vm.pulse_timers().unwrap().output, ["old"]);
        toggle(&vm, 1, true);
        toggle(&vm, 0, false);
        assert_eq!(vm.active_timers(), 1);
        thread::sleep(Duration::from_millis(25));
        assert_eq!(vm.pulse_timers().unwrap().output, ["new"]);
        assert!(!vm.has_active_timers());
    }

    #[test]
    fn failing_callback_cannot_disarm_its_successor() {
        let (_child, vm) = start(scripts(
            "",
            &[(
                r#"
            local t = createTimer(nil, false)
            t.Interval = 5
            t.OnTimer = function()
                t.destroy()
                createTimer(5, function() print('successor') end)
                error('old timer')
            end
            t.Enabled = true
        "#,
                "",
            )],
        ));
        toggle(&vm, 0, true);
        thread::sleep(Duration::from_millis(25));
        let first = vm.pulse_timers().unwrap();
        assert_eq!(first.errors.len(), 1);
        thread::sleep(Duration::from_millis(25));
        let mut output = first.output;
        output.extend(vm.pulse_timers().unwrap().output);
        assert_eq!(output, ["successor"]);
        assert!(!vm.has_active_timers());
    }

    #[test]
    fn destroyed_timers_and_handlers_are_collectable_while_active() {
        let (_child, vm) = start(scripts(
            "",
            &[(
                r#"
            local refs = setmetatable({}, {__mode='v'})
            for i=1,300 do
                local t = createTimer(nil,false)
                t.OnTimer = function() print(i) end
                refs[i] = t
                t.destroy()
            end
            collectgarbage()
            collectgarbage()
            assert(next(refs) == nil)
        "#,
                "",
            )],
        ));
        toggle(&vm, 0, true);
        assert_eq!(vm.take_entry_changes(), BTreeMap::from([(0, true)]));
    }

    #[test]
    fn body_failure_discards_nested_activation_without_running_user_cleanup() {
        let (_child, vm) = start(scripts(
            "",
            &[
                (
                    "getAddressList().getMemoryRecordByID(2).Active=true; error('failed')",
                    "",
                ),
                (
                    "createTimer(5000, function() end)",
                    "print('unexpected cleanup')",
                ),
            ],
        ));
        let report = vm.execute_entry(0, true, &BTreeMap::new()).unwrap();
        assert!(report.error.unwrap().contains("failed"));
        assert!(report.output.is_empty());
        assert_eq!(report.active_timers, 0);
        assert_eq!(
            vm.take_entry_changes(),
            BTreeMap::from([(0, false), (1, false)])
        );
        toggle(&vm, 1, true);
        assert_eq!(vm.active_timers(), 1);
    }

    #[test]
    fn post_failure_rolls_back_new_cycles_only_and_allows_retry() {
        let (_child, vm) = start(scripts(
            r#"
            function onMemRecPostExecute(r,on,ok)
                if r.ID == 1 and on and not failed then failed=true; error('post failed') end
            end
        "#,
            &[
                (
                    "print('body'); getAddressList().getMemoryRecordByID(2).Active=true; createTimer(5000, function() end)",
                    "print('stop')",
                ),
                ("createTimer(5000, function() end)", ""),
                (
                    "getAddressList().getMemoryRecordByID(2).Active=true; error('nested')",
                    "",
                ),
            ],
        ));
        let err = vm
            .execute_entry(0, true, &BTreeMap::new())
            .unwrap()
            .error
            .unwrap();
        assert!(err.contains("post failed"));
        assert_eq!(vm.active_timers(), 0);
        assert_eq!(
            vm.take_entry_changes(),
            BTreeMap::from([(0, false), (1, false)])
        );
        assert_eq!(toggle(&vm, 0, true), ["body"]);
        assert_eq!(vm.active_timers(), 2);
        assert_eq!(toggle(&vm, 0, false), ["stop"]);
        assert!(toggle(&vm, 0, false).is_empty());
        assert_eq!(
            vm.take_entry_changes(),
            BTreeMap::from([(0, false), (1, true)])
        );
        assert!(
            vm.execute_entry(2, true, &BTreeMap::new())
                .unwrap()
                .error
                .is_some()
        );
        assert_eq!(vm.active_timers(), 1);
        assert_eq!(vm.take_entry_changes(), BTreeMap::from([(2, false)]));
        vm.shutdown();
        assert_eq!(vm.active_timers(), 0);
        assert!(!vm.has_active_timers());
    }

    #[test]
    fn initializer_and_timer_publish_final_record_state() {
        let (_child, vm) = start(scripts(
            "getAddressList().getMemoryRecordByID(1).Active=true",
            &[(
                "createTimer(5,function() getAddressList().getMemoryRecordByID(1).Active=false end)",
                "print('stop')",
            )],
        ));
        assert_eq!(vm.take_entry_changes(), BTreeMap::from([(0, true)]));
        thread::sleep(Duration::from_millis(25));
        assert_eq!(vm.pulse_timers().unwrap().output, ["stop"]);
        assert_eq!(vm.take_entry_changes(), BTreeMap::from([(0, false)]));
        assert!(vm.take_entry_changes().is_empty());
    }

    #[test]
    fn startup_cancel_flag_releases_an_unanswered_prompt() {
        let child = Launched::spawn(Command::new("sleep").arg("15")).unwrap();
        let session = Arc::new(child.attach().unwrap());
        let (bridge, rx) = ui_channel(None);
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let worker = thread::spawn(move || {
            PersistentLiveLua::start_cancellable(
                scripts("inputQuery('title','value','')", &[]),
                session,
                WritePolicy::PrivateData,
                Duration::from_secs(2),
                Some(Arc::new(bridge)),
                Some(flag),
            )
            .is_err()
        });
        let request = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        cancel.store(true, SeqCst);
        let deadline = Instant::now() + Duration::from_secs(1);
        while !worker.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        let exited = worker.is_finished();
        drop(request);
        assert!(worker.join().unwrap());
        assert!(exited, "startup waited for a reply after cancellation");
    }
}
