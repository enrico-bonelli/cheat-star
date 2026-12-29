//! Step 11 live regression tests for `PersistentLiveLua`, real-time timers,
//! interactive UI/clipboard bridge with timeout suspension, and lifecycle cleanup.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use cheat_star::{
    Table,
    lua::{FnUiBridge, PersistentLiveLua, UiAnswer, UiPrompt, ui_channel},
    scan::{AccessError, Process, Session, WatchAccess, WritePolicy},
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

/// The script of a record is undone when its `luacall` fails, but memory that
/// something may still use is never freed.
#[test]
fn a_failed_luacall_undoes_the_script_in_a_live_game() {
    let target = Target::start();
    let session = target.attach_writable();
    let score = target.fields["score"];
    let word = |at: u64| {
        let bytes = session.read_bytes(at, 4).unwrap();
        u32::from_le_bytes(bytes.try_into().unwrap())
    };
    let before = word(score);
    let script = |extra: &str, call: &str| {
        format!(
            "[ENABLE]\nalloc(newmem,64)\nlabel(spot)\nregistersymbol(spot)\nnewmem:\nspot:\nret\n\
             {score:X}:\ndd #777\n{extra}\nluacall({call})\n[DISABLE]\nluacall(print())\n"
        )
    };
    let see = format!("assert(readInteger(0x{score:X}) == 777)");
    let scripts = [
        script("", &format!("{see} error('boom')")),
        // Stopped by the time or instruction limit.
        script("", "while true do end"),
        // Writes of the command itself stay, and may lead into the cave.
        script("", "writeInteger(getAddress('spot') + 8, 1) error('boom')"),
        script("createthread(newmem)", "error('boom')"),
        script("", &see),
    ];
    let entries: String = scripts
        .iter()
        .enumerate()
        .map(|(id, script)| {
            format!(
                "<CheatEntry><ID>{id}</ID><Description>\"s{id}\"</Description>\
                 <VariableType>Auto Assembler Script</VariableType>\
                 <AssemblerScript><![CDATA[{script}]]></AssemblerScript></CheatEntry>"
            )
        })
        .collect();
    let table = Table::parse(format!(
        "<CheatTable><CheatEntries>{entries}</CheatEntries></CheatTable>"
    ))
    .unwrap();
    let vm = PersistentLiveLua::start(
        table.clone(),
        Arc::clone(&session),
        WritePolicy::CodePatch,
        Duration::from_secs(1),
        None,
    )
    .unwrap();
    for (index, reason, caves) in [
        (0, "boom", 0),
        (1, "limit", 0),
        (2, "boom", 1),
        (3, "boom", 2),
    ] {
        let run = vm.execute_entry(index, true, &BTreeMap::new());
        let error = match &run {
            Ok(run) => run.error.clone().unwrap_or_default(),
            Err(err) => format!("{err:#}"),
        };
        assert!(error.to_lowercase().contains(reason), "{index}: {error}");
        assert_eq!(word(score), before, "script {index}");
        let found = session.remote_allocations().len();
        // A started thread also has memory of its own.
        assert!(
            found == caves || index == 3 && found > caves,
            "{index}: {found}"
        );
        if let Ok(run) = run {
            assert!(!run.symbols.contains_key("spot"), "script {index}");
        }
    }
    // Time that runs out before the instructions do, as on a busy computer.
    let hurried = PersistentLiveLua::start(
        table,
        Arc::clone(&session),
        WritePolicy::CodePatch,
        Duration::from_millis(100),
        None,
    )
    .unwrap();
    let caves = session.remote_allocations().len();
    let run = hurried.execute_entry(1, true, &BTreeMap::new());
    let error = match run {
        Ok(run) => run.error.unwrap_or_default(),
        Err(err) => format!("{err:#}"),
    };
    assert!(error.contains("time limit"), "{error}");
    assert_eq!(word(score), before);
    assert_eq!(session.remote_allocations().len(), caves);
    drop(hurried);

    let run = vm.execute_entry(4, true, &BTreeMap::new()).unwrap();
    assert!(run.error.is_none(), "{:?}", run.error);
    assert_eq!(word(score), 777);
    assert!(run.symbols.contains_key("spot"));
    drop(vm);
    target.quit();
}

/// Undoing it would put back a jump into memory that is gone.
#[test]
fn a_failed_luacall_never_restores_code_that_leads_into_freed_memory() {
    let target = Target::start();
    let session = target.attach_writable();
    let score = target.fields["score"];
    let table = Table::parse(format!(
        r#"<CheatTable><CheatEntries><CheatEntry><ID>0</ID><Description>"a"</Description>
<VariableType>Auto Assembler Script</VariableType><AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
local ok, info = autoAssemble("alloc(mem,64)\nmem:\nret\n{score:X}:\ndd #777")
assert(ok, tostring(info))
local ok, err = autoAssemble("{score:X}:\ndd #5\ndealloc(mem)\nluacall(error('boom'))", info)
assert(not ok and err:find('boom'), tostring(err))
assert(readInteger(0x{score:X}) == 5)
[DISABLE]
]]></AssemblerScript></CheatEntry></CheatEntries></CheatTable>"#
    ))
    .unwrap();
    let vm = PersistentLiveLua::start(
        table,
        Arc::clone(&session),
        WritePolicy::CodePatch,
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    let run = vm.execute_entry(0, true, &BTreeMap::new()).unwrap();
    assert!(run.error.is_none(), "{:?}", run.error);
    assert!(session.remote_allocations().is_empty());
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
    fn body_failure_runs_disable_of_nested_activation() {
        let (_child, vm) = start(scripts(
            "",
            &[
                (
                    "getAddressList().getMemoryRecordByID(2).Active=true; error('failed')",
                    "",
                ),
                ("createTimer(5000, function() end)", "print('cleanup')"),
            ],
        ));
        let report = vm.execute_entry(0, true, &BTreeMap::new()).unwrap();
        assert!(report.error.unwrap().contains("failed"));
        assert_eq!(report.output, ["cleanup"]);
        assert_eq!(report.active_timers, 0);
        assert_eq!(
            vm.take_entry_changes(),
            BTreeMap::from([(0, false), (1, false)])
        );
        toggle(&vm, 1, true);
        assert_eq!(vm.active_timers(), 1);
    }

    #[test]
    fn failed_parent_undoes_dependencies_newest_first_but_keeps_older_ones() {
        let on = |id| format!("getAddressList().getMemoryRecordByID({id}).Active=true");
        for failure in ["error('failed')", "while true do end"] {
            let parent = format!("{};{};{};{failure}", on(2), on(3), on(4));
            let (_child, vm) = start(scripts(
                "",
                &[
                    (&parent, "print('parent off')"),
                    ("print('B on')", "print('B off')"),
                    ("print('C on')", "print('C off')"),
                    ("print('D on')", "print('D off')"),
                ],
            ));
            toggle(&vm, 1, true);
            vm.take_entry_changes();
            let report = vm.execute_entry(0, true, &BTreeMap::new()).unwrap();
            assert!(report.error.is_some());
            // B was active before. The parent never finished its [ENABLE].
            assert_eq!(
                report.output,
                ["C on", "D on", "D off", "C off"],
                "{failure}"
            );
            let changes = vm.take_entry_changes();
            assert_eq!(
                changes,
                BTreeMap::from([(0, false), (2, false), (3, false)])
            );
            toggle(&vm, 1, false);
        }
    }

    #[test]
    fn dependency_that_cannot_be_disabled_stays_active() {
        let (_child, vm) = start(scripts(
            "",
            &[
                (
                    "getAddressList().getMemoryRecordByID(2).Active=true; error('failed')",
                    "",
                ),
                ("", "if not fixed then error('stuck') end"),
                ("fixed = true", ""),
            ],
        ));
        let report = vm.execute_entry(0, true, &BTreeMap::new()).unwrap();
        let error = report.error.unwrap();
        assert!(error.contains("failed"), "{error}");
        assert!(
            error.contains("Rollback failed") && error.contains("stuck"),
            "{error}"
        );
        assert_eq!(
            vm.take_entry_changes(),
            BTreeMap::from([(0, false), (1, true)])
        );
        // The user can still turn it off once the cause is gone.
        toggle(&vm, 2, true);
        toggle(&vm, 1, false);
        assert!(!vm.take_entry_changes()[&1]);
    }

    #[test]
    fn native_library_loops_obey_the_timeout() {
        let bodies = [
            (
                "('a'):rep(3000):find(('a-'):rep(12)..'b')",
                "wall time limit",
            ),
            (
                "('a'):rep(3000):gsub(('a-'):rep(12)..'b', print)",
                "wall time limit",
            ),
            (
                "for _ in ('a'):rep(3000):gmatch(('a-'):rep(12)..'b') do end",
                "wall time limit",
            ),
            (
                "setmetatable({}, {__gc=function() while true do end end})",
                "__gc",
            ),
            (
                "table.move({}, 1, math.maxinteger-1, 2)",
                "too many elements",
            ),
            ("assert((''):rep(math.maxinteger) == '')", ""),
        ];
        for (body, expected) in bodies {
            let (_child, vm) = start(scripts("", &[(body, "")]));
            vm.set_command_timeout(Duration::from_millis(200)).unwrap();
            let begin = Instant::now();
            let report = vm.execute_entry(0, true, &BTreeMap::new()).unwrap();
            assert!(begin.elapsed() < Duration::from_secs(3), "{body}");
            let error = report.error.unwrap_or_default();
            assert!(error.to_lowercase().contains(expected), "{body}: {error}");
            assert_eq!(error.is_empty(), expected.is_empty(), "{body}: {error}");
        }
    }

    #[test]
    fn replaced_string_functions_keep_their_contract() {
        let body = r#"
            assert(select('#', ('abc'):find('x')) == 1)
            local a, b, c = ('key=val'):find('(%w+)=', 1); assert(a == 1 and b == 4 and c == 'key')
            assert(('a.b'):find('.', 1, true) == 2 and ('abc'):find('b', -2) == 2)
            assert(('abc'):find('', 10) == nil and ('abc'):find('', 4) == 4)
            assert(('  x '):match('^%s*(.-)%s*$') == 'x' and ('abc'):match('()b') == 2)
            local out = {}
            for k, v in ('a=1,b=2'):gmatch('(%w)=(%w)') do out[#out+1] = k..v end
            assert(table.concat(out, ' ') == 'a1 b2')
            out = {}; for w in ('abc'):gmatch('') do out[#out+1] = w end; assert(#out == 4)
            assert(('hello'):gsub('l', {l='L'}) == 'heLLo')
            assert(('hello'):gsub('(h)(e)', '%2%1') == 'ehllo')
            assert(select(2, ('aaa'):gsub('a', 'b', 2)) == 2)
            assert(('abc'):gsub('%w', function(c) if c == 'b' then return 7 end end) == 'a7c')
            assert(('abc'):gsub('', '-') == '-a-b-c-' and ('aa'):gsub('^a', 'b') == 'ba')
            assert(string.find(12345, 34) == 3 and ('ab'):rep(2, ',') == 'ab,ab')
            local ok, err = pcall(function() return ('a'):find('[a') end)
            assert(not ok and tostring(err):find("malformed pattern (missing ']')", 1, true), err)
            ok, err = pcall(string.gsub, 'a', 'a', function() return {} end)
            assert(not ok and tostring(err):find('invalid replacement value (a table)', 1, true), err)
            ok, err = pcall(string.gsub, 'a', 'a', function() error({code=5}) end)
            assert(not ok and err.code == 5)
            assert(#table.move({1,2,3}, 1, 3, 2) == 4)
        "#;
        let (_child, vm) = start(scripts("", &[(body, "")]));
        toggle(&vm, 0, true);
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

    fn metric(err: &str, label: &str) -> u64 {
        err.split_once(label)
            .unwrap_or_else(|| panic!("missing {label} in {err}"))
            .1
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }

    fn native_metrics(err: &str, name: &str) -> (u64, f64, f64) {
        let (_, profile) = err
            .split_once("\nNative APIs (calls | total ms | max ms)\n")
            .unwrap_or_else(|| panic!("missing profile in {err}"));
        let row = profile
            .lines()
            .find(|line| line.split(" | ").next() == Some(name))
            .unwrap_or_else(|| panic!("missing {name} in {err}"));
        let fields: Vec<_> = row.split(" | ").collect();
        assert_eq!(fields.len(), 4, "{row}");
        (
            fields[1].parse().unwrap(),
            fields[2].parse().unwrap(),
            fields[3].parse().unwrap(),
        )
    }

    fn assert_interrupted_sleep(err: &str, calls: u64) {
        let sleep = metric(err, " · sleep ");
        assert!(sleep > 0 && sleep < 600, "{err}");
        assert!(sleep <= metric(err, " · execution "), "{err}");
        assert_eq!(metric(err, " · sleep calls "), calls, "{err}");
        let (measured, total, max) = native_metrics(err, "liveSleep");
        assert_eq!(measured, calls, "{err}");
        assert!(total >= sleep as f64 && max > 0. && max <= total, "{err}");
        if calls == 1 {
            assert_eq!(max, total, "{err}");
        } else {
            assert!(max < total, "{err}");
        }
        assert_eq!(
            err.matches("Lua wall time limit exceeded").count(),
            1,
            "{err}"
        );
        assert!(
            err.contains("stack traceback:") && err.contains("liveSleep"),
            "{err}"
        );
    }

    fn assert_cpu_components(profile: &cheat_star::lua::LuaProfile) {
        let json = serde_json::to_value(profile).unwrap();
        let check = |obj: &Value, prefix: &str| {
            let time = |key| obj[format!("{prefix}cpu_{key}")].as_f64().unwrap();
            let (total, user, kernel) = (time("ms"), time("user_ms"), time("kernel_ms"));
            // The thread clock and getrusage are sampled independently.
            assert!(total >= 0. && user >= 0. && kernel >= 0., "{obj}");
        };
        check(&json, "execution_");
        for api in json["apis"].as_array().unwrap() {
            check(api, "");
        }
    }

    #[test]
    fn successful_profiles_include_wall_cpu_and_json_without_script_output() {
        let (_child, vm) = start(scripts(
            "print('private initializer')",
            &[(
                "sleep(20); sleep(10); print('private output')",
                "print('done')",
            )],
        ));
        let history = vm.profiles();
        assert_eq!(history.snapshots()[0].phase, "initialization");
        assert_eq!(toggle(&vm, 0, true), ["private output"]);
        let selected = history.snapshots()[0].clone();
        assert_eq!(selected.phase, "[ENABLE] #1@0");
        assert_eq!(selected.outcome, "ok");
        assert!(selected.execution_wall_ms >= 30.);
        assert_cpu_components(&selected);
        assert_cpu_components(&history.snapshots()[1]);
        let sleep = selected
            .apis
            .iter()
            .find(|r| r.name == "liveSleep")
            .unwrap();
        assert_eq!(sleep.calls, 2);
        assert!(sleep.p50_ms <= sleep.mean_ms && sleep.mean_ms <= sleep.max_ms);
        assert_eq!(sleep.p95_ms, sleep.p99_ms);
        assert!((sleep.p99_ms - sleep.max_ms).abs() < 1e-6);
        assert!(sleep.cpu_ms.unwrap() < sleep.total_ms);
        assert!(
            (sleep.wall_percent - 100. * sleep.total_ms / selected.execution_wall_ms).abs() < 1e-6
        );
        let json = selected.to_json().unwrap();
        assert!(!json.contains("private"));
        let doc: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(doc["outcome"], "ok");
        assert!(doc["apis"][0]["p99_ms"].is_number());
        assert_eq!(toggle(&vm, 0, false), ["done"]);
        let latest = history.snapshots();
        assert_eq!(latest.len(), 3);
        assert!(latest[0].apis.iter().all(|r| r.name != "liveSleep"));
        vm.pulse_timers().unwrap();
        assert_eq!(history.snapshots().len(), 3);
        for _ in 0..10 {
            toggle(&vm, 0, true);
            toggle(&vm, 0, false);
        }
        assert_eq!(history.snapshots().len(), 20);
        assert_eq!(selected.to_json().unwrap(), json);
    }

    #[test]
    fn recurring_timers_keep_latest_snapshot_without_evicting_commands() {
        let (_child, vm) = start(scripts(
            "",
            &[(
                "timer=createTimer(); timer.Interval=1; timer.OnTimer=function() print('tick') end; timer.Enabled=true",
                "",
            )],
        ));
        toggle(&vm, 0, true);
        for _ in 0..3 {
            thread::sleep(Duration::from_millis(10));
            let report = vm.pulse_timers().unwrap();
            assert!(report.fired > 0 && report.errors.is_empty(), "{report:?}");
        }
        let profiles = vm.profiles().snapshots();
        assert_eq!(profiles.len(), 3);
        assert_eq!(profiles[0].phase, "timers");
        assert_cpu_components(&profiles[0]);
        assert_eq!(profiles[0].outcome, "ok");
        assert!(profiles[0].apis.iter().any(|r| r.name == "print"));
        assert_eq!(profiles[1].phase, "[ENABLE] #1@0");
    }

    #[test]
    fn changing_timeout_preserves_queued_work_and_recovers_timers_after_abort() {
        let (_child, vm) = start(scripts(
            "shared=createTimer(nil,false); shared.Interval=5; attempts=0",
            &[
                (
                    "sleep(140); createTimer(5, function() print('existing') end)",
                    "",
                ),
                (
                    r#"
                    attempts=attempts+1
                    if attempts==1 then
                        shared.OnTimer=function() print('stale callback') end
                        shared.Enabled=true
                        createTimer(5, function() print('stale timer') end)
                        getAddressList().getMemoryRecordByID(3).Active=true
                        sleep(500)
                    else
                        assert(shared.OnTimer==nil)
                        print('retry '..attempts)
                    end
                "#,
                    "print('disabled')",
                ),
                ("createTimer(5, function() print('stale child') end)", ""),
            ],
        ));
        assert!(vm.set_command_timeout(Duration::ZERO).is_err());
        assert!(vm.set_command_timeout(Duration::MAX).is_err());
        let first = vm
            .submit_execute_entry(0, true, BTreeMap::new(), None)
            .unwrap();
        vm.set_command_timeout(Duration::from_millis(100)).unwrap();
        let first = first.recv_timeout(Duration::from_secs(3)).unwrap().unwrap();
        assert_eq!(first.error, None);
        assert_eq!(vm.profiles().snapshots()[0].timeout_ms, 2000.);
        assert_eq!(vm.take_entry_changes().get(&0), Some(&true));
        let aborted = vm.execute_entry(1, true, &BTreeMap::new()).unwrap();
        let error = aborted.error.unwrap();
        assert!(
            error.contains("wall time limit exceeded") && error.contains("limit 100 ms"),
            "{error}"
        );
        assert_eq!(aborted.active_timers, 1);
        assert_eq!(
            vm.take_entry_changes(),
            BTreeMap::from([(1, false), (2, false)])
        );
        let pulse = vm.pulse_timers().unwrap();
        assert_eq!(pulse.output, ["existing"]);
        assert!(pulse.errors.is_empty(), "{pulse:?}");
        assert_eq!(pulse.active_timers, 0);
        assert_eq!(vm.profiles().snapshots()[0].timeout_ms, 100.);
        vm.set_command_timeout(Duration::from_millis(350)).unwrap();
        assert_eq!(toggle(&vm, 1, true), ["retry 2"]);
        assert_eq!(vm.profiles().snapshots()[0].timeout_ms, 350.);
        assert_eq!(toggle(&vm, 1, false), ["disabled"]);
        assert_eq!(vm.active_timers(), 0);
    }

    #[test]
    fn timer_timeout_does_not_repeat_or_block_the_next_callback() {
        let (_child, vm) = start(scripts(
            "",
            &[
                (
                    "slow=createTimer(nil,false); slow.Interval=1; slow.OnTimer=function() sleep(500) end; slow.Enabled=true",
                    "",
                ),
                ("createTimer(5, function() print('alive') end)", ""),
            ],
        ));
        vm.set_command_timeout(Duration::from_millis(100)).unwrap();
        toggle(&vm, 0, true);
        thread::sleep(Duration::from_millis(10));
        let failed = vm.pulse_timers().unwrap();
        assert!(
            failed.errors.join(" ").contains("wall time limit exceeded"),
            "{failed:?}"
        );
        assert_eq!(failed.active_timers, 0);
        toggle(&vm, 1, true);
        thread::sleep(Duration::from_millis(15));
        let next = vm.pulse_timers().unwrap();
        assert!(next.errors.is_empty(), "{next:?}");
        assert_eq!(next.output, ["alive"]);
        assert_eq!(next.active_timers, 0);
    }

    #[test]
    fn scripts_choose_the_text_shown_in_a_row() {
        let on = "
            local n = 0
            local function row(id) return getAddressList().getMemoryRecordByID(id) end
            row(1).OnGetDisplayValue = function(r, usual) n = n + 1 return true, r.ID..usual..n end
            row(2).OnGetDisplayValue = function() return false, 'unused' end
            row(3).OnGetDisplayValue = function() error('broken') end
            assert(not pcall(function() row(3).OnGetDisplayValue = 5 end))";
        let hang = "memrec.OnGetDisplayValue = function() while true do end end";
        let (_child, vm) = start(scripts("", &[(on, ""), ("", ""), ("", ""), (hang, "")]));
        let (wake, woken) = std::sync::mpsc::channel();
        vm.enable_auto_timers(Duration::from_millis(5), move || {
            let _ = wake.send(());
        })
        .unwrap();
        let next = || woken.recv_timeout(Duration::from_secs(10)).unwrap();
        toggle(&vm, 0, true);
        next();
        let first = vm.display_value(0).unwrap();
        assert!(first.starts_with("1<script>"), "{first}");
        assert_eq!((vm.display_value(1), vm.display_value(2)), (None, None));
        // It keeps following the script without any command.
        next();
        assert_ne!(vm.display_value(0).unwrap(), first);
        // Turning the entry off releases its callbacks.
        toggle(&vm, 0, false);
        while vm.display_value(0).is_some() {
            next();
        }
        // A callback that hangs is stopped, and the VM still works.
        toggle(&vm, 3, true);
        toggle(&vm, 3, false);
    }

    #[test]
    fn a_search_can_return_more_rows_than_a_menu() {
        let search = "
            local list = AOBScan('5A 5A 5A 5A', '', 1, '8')
            assert(list.Count > 16384 and list.Count < 262144, list.Count)
            assert(readBytes(list[list.Count-1], 1) == 0x5A)
            list.destroy()";
        let table = scripts("", &[(search, "")]);
        let code = "import sys\nb = b'Z' * (1 << 20)\nprint('ok', flush=True)\nsys.stdin.read()";
        let mut command = Command::new("python3");
        command.args(["-ISc", code]);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = Launched::spawn(&mut command).unwrap();
        let mut ready = String::new();
        BufReader::new(child.child_mut().stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        let session = Arc::new(child.attach().unwrap());
        let limit = Duration::from_secs(5);
        let vm = PersistentLiveLua::start(table, session, WritePolicy::PrivateData, limit, None)
            .unwrap();
        toggle(&vm, 0, true);
    }

    #[test]
    fn memory_searches_do_not_spend_the_time_limit() {
        let search = "for _ = 1, 12 do AOBScan('4C 75 61 ?? 13 37 C0 DE FE ED') end";
        let table = scripts("", &[(search, ""), ("while true do end", "")]);
        // `dd` keeps one block of this size in memory.
        let args = ["if=/dev/zero", "of=/dev/null", "bs=256M"].map(Into::into);
        let child = Launched::command("dd", &args).unwrap();
        let session = Arc::new(child.attach().unwrap());
        let started = Instant::now();
        let big = |s: &Session| {
            let regions = s.readable_regions().unwrap();
            regions
                .iter()
                .any(|r| r.span.end - r.span.start >= 256 << 20)
        };
        while !big(&session) {
            assert!(started.elapsed() < Duration::from_secs(5));
            thread::yield_now();
        }
        let limit = Duration::from_millis(250);
        let vm = PersistentLiveLua::start(table, session, WritePolicy::PrivateData, limit, None)
            .unwrap();
        let begin = Instant::now();
        assert_eq!(toggle(&vm, 0, true), Vec::<String>::new());
        assert!(begin.elapsed() > limit, "{:?}", begin.elapsed());
        // Newest first.
        let profile = vm.profiles().snapshots().remove(0);
        assert!(profile.search_ms > 250., "{profile:?}");
        assert_eq!(profile.ui_wait_ms, 0.);
        let stuck = vm.execute_entry(1, true, &BTreeMap::new()).unwrap();
        assert!(stuck.error.unwrap().contains("time limit"));
    }

    #[test]
    fn diagnostic_instruction_limit_and_next_command() {
        let (_child, vm) = start(scripts(
            "",
            &[("while true do end", ""), ("print('ok')", "")],
        ));
        let err = vm
            .execute_entry(0, true, &BTreeMap::new())
            .unwrap()
            .error
            .unwrap();
        assert!(
            err.contains("Lua instruction limit exceeded · [ENABLE] #1@0"),
            "{err}"
        );
        assert!(
            err.contains("instructions ~100000000 · instruction limit 100000000"),
            "{err}"
        );
        assert_eq!(
            err.matches("Lua instruction limit exceeded").count(),
            1,
            "{err}"
        );
        assert!(err.contains("Enable:1:"), "{err}");
        assert_eq!(metric(&err, " · sleep calls "), 0);
        assert!(!err.contains("wall time"), "{err}");
        assert_eq!(toggle(&vm, 1, true), ["ok"]);
    }

    #[test]
    fn diagnostic_external_cancel_is_not_a_timeout() {
        let child = Launched::spawn(Command::new("sleep").arg("15")).unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        let stop = flag.clone();
        let bridge = Arc::new(FnUiBridge(move |_| {
            stop.store(true, SeqCst);
            None
        }));
        let vm = PersistentLiveLua::start_cancellable(
            scripts("", &[("inputQuery('title','value','')", "")]),
            Arc::new(child.attach().unwrap()),
            WritePolicy::PrivateData,
            Duration::from_secs(5),
            Some(bridge),
            Some(flag),
        )
        .unwrap();
        let err = vm
            .execute_entry(0, true, &BTreeMap::new())
            .unwrap()
            .error
            .unwrap();
        assert!(
            err.contains("Lua execution cancelled · [ENABLE] #1@0"),
            "{err}"
        );
        assert!(err.contains("limit 5000 ms"), "{err}");
        assert_eq!(native_metrics(&err, "uiPrompt").0, 1);
        assert_eq!(vm.profiles().snapshots()[0].outcome, "cancelled");
        assert!(!err.contains("wall time"), "{err}");
    }

    #[test]
    fn diagnostic_startup_disable_and_timer_have_separate_clocks() {
        let child = Launched::spawn(Command::new("sleep").arg("15")).unwrap();
        let session = Arc::new(child.attach().unwrap());
        let timeout = Duration::from_millis(150);
        let err = PersistentLiveLua::start(
            scripts("sleep(600)", &[]),
            session.clone(),
            WritePolicy::PrivateData,
            timeout,
            None,
        )
        .err()
        .expect("initialization should time out")
        .to_string();
        assert!(
            err.contains("Lua wall time limit exceeded · initialization · elapsed "),
            "{err}"
        );
        assert!(err.contains("limit 150 ms"), "{err}");
        assert_interrupted_sleep(&err, 1);

        let vm = PersistentLiveLua::start(
            scripts(
                "",
                &[(
                    "sleep(5); createTimer(1, function() sleep(600) end)",
                    "sleep(5); sleep(600)",
                )],
            ),
            session,
            WritePolicy::PrivateData,
            timeout,
            None,
        )
        .unwrap();
        toggle(&vm, 0, true);
        thread::sleep(Duration::from_millis(15));
        let report = vm.pulse_timers().unwrap();
        let err = report.errors.join(" | ");
        assert_interrupted_sleep(&err, 1);
        assert!(err.contains(" · timers · elapsed "), "{err}");
        assert!(err.contains("limit 150 ms"), "{err}");
        let err = vm
            .execute_entry(0, false, &BTreeMap::new())
            .unwrap()
            .error
            .unwrap();
        assert!(
            err.contains("Lua wall time limit exceeded · [DISABLE] #1@0"),
            "{err}"
        );
        assert_interrupted_sleep(&err, 2);
        assert!(
            err.contains("P50/P95/P99") && err.contains("execution CPU"),
            "{err}"
        );
        let snapshots = vm.profiles().snapshots();
        assert!(err.matches(" · CPU user ").count() >= 2, "{err}");
        assert!(err.matches(" · CPU kernel ").count() >= 2, "{err}");
        assert_cpu_components(&snapshots[0]);
        assert_cpu_components(&snapshots[1]);
        assert_eq!(snapshots[0].outcome, "timeout");
        assert_eq!(
            snapshots[0]
                .apis
                .iter()
                .find(|r| r.name == "liveSleep")
                .unwrap()
                .calls,
            2
        );
        assert_eq!(snapshots[1].phase, "timers");
        assert_eq!(snapshots[1].outcome, "timeout");
    }

    #[test]
    fn diagnostic_separates_human_wait_from_counted_time() {
        let child = Launched::spawn(Command::new("sleep").arg("15")).unwrap();
        let bridge = Arc::new(FnUiBridge(|_| {
            thread::sleep(Duration::from_millis(220));
            Some(UiAnswer::Input(Some(String::new())))
        }));
        let vm = PersistentLiveLua::start(
            scripts(
                "",
                &[(
                    "inputQuery('title','value','')\npcall(function() sleep(600) end)",
                    "",
                )],
            ),
            Arc::new(child.attach().unwrap()),
            WritePolicy::PrivateData,
            Duration::from_millis(150),
            Some(bridge),
        )
        .unwrap();
        let err = vm
            .execute_entry(0, true, &BTreeMap::new())
            .unwrap()
            .error
            .unwrap();
        let waited = metric(&err, "UI wait ");
        let counted = metric(&err, "counted ");
        assert!(waited >= 220 && counted >= 150, "{err}");
        assert!(
            metric(&err, "elapsed ").abs_diff(counted + waited) <= 1,
            "{err}"
        );
        assert!(
            counted.abs_diff(metric(&err, " · preparation ") + metric(&err, " · execution ")) <= 1,
            "{err}"
        );
        assert_interrupted_sleep(&err, 1);
        assert!(err.contains("Enable:2:"), "{err}");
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
            .err()
            .expect("startup should be cancelled")
            .to_string()
        });
        let request = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        cancel.store(true, SeqCst);
        let deadline = Instant::now() + Duration::from_secs(1);
        while !worker.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        let exited = worker.is_finished();
        drop(request);
        let err = worker.join().unwrap();
        assert!(
            err.contains("Lua execution cancelled · initialization"),
            "{err}"
        );
        assert!(!err.contains("wall time"), "{err}");
        assert!(exited, "startup waited for a reply after cancellation");
    }
}

#[test]
fn live_lua_32k_consecutive_read_bytes_fast_and_cache_safe() {
    let mut target = Target::start();
    let session = target.attach_writable();

    const SPAN_LEN: usize = 32_768;
    let buf_addr = session.allocate_memory(SPAN_LEN, None).unwrap();
    let expected: Vec<u8> = (0..SPAN_LEN)
        .map(|i| ((i.wrapping_mul(131).wrapping_add(17)) & 0xFF) as u8)
        .collect();
    session.write_bytes(buf_addr, &expected).unwrap();

    let table = Table::parse(format!(
        r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Same 32 KiB Loop"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
local function same(base, n)
  for i = 0, n - 1 do
    local b = readByte(base + i)
    if b ~= ((i * 131 + 17) & 0xFF) then
      return false, i, b
    end
  end
  return true
end
local ok, bad_i, bad_b = same(0x{buf_addr:X}, {SPAN_LEN})
assert(ok, 'mismatch at ' .. tostring(bad_i) .. ': ' .. tostring(bad_b))
print('matched', {SPAN_LEN})
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
    <CheatEntry>
      <ID>2</ID>
      <Description>"Read Dynamic Address"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
local addr = getAddress('dyn_target')
local v = readByte(addr)
assert(v ~= nil, 'expected readable byte at ' .. string.format('%X', addr))
print('byte=' .. tostring(v))
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
    <CheatEntry>
      <ID>3</ID>
      <Description>"Read After Exit"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
local v = readByte(0x{buf_addr:X})
print('unexpected=' .. tostring(v))
[DISABLE]
]]></AssemblerScript>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#
    ))
    .unwrap();

    let vm = PersistentLiveLua::start(
        table,
        Arc::clone(&session),
        WritePolicy::CodePatch,
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    let empty = BTreeMap::new();

    // 1. 32,768 consecutive readByte(base + i) calls must all match and complete well under 2000 ms.
    let t0 = Instant::now();
    let step = vm.execute_entry(0, true, &empty).unwrap();
    let elapsed_ms = t0.elapsed().as_millis();
    assert!(step.error.is_none(), "{:?}", step.error);
    assert_eq!(step.output, vec![format!("matched\t{SPAN_LEN}")]);
    eprintln!(
        "live_lua_32k_consecutive_read_bytes_fast_and_cache_safe: 32768 readByte calls completed in {elapsed_ms} ms"
    );
    assert!(
        elapsed_ms < 2000,
        "32,768 consecutive readByte calls took {elapsed_ms} ms (expected < 2000 ms)"
    );

    // 2a. Cache invalidation on remote_mmap right after warming read_maps:
    //     immediately readable via readByte without waiting for the 250 ms TTL.
    let fresh_page = session.allocate_memory(4096, None).unwrap();
    session.write_bytes(fresh_page, &[0xAB]).unwrap();
    let dyn_syms = BTreeMap::from([("dyn_target".to_owned(), fresh_page)]);
    let t_mmap = Instant::now();
    let mmap_step = vm.execute_entry(1, true, &dyn_syms).unwrap();
    assert!(mmap_step.error.is_none(), "{:?}", mmap_step.error);
    assert_eq!(mmap_step.output, vec!["byte=171"]);
    assert!(
        t_mmap.elapsed() < Duration::from_millis(200),
        "fresh remote_mmap read took unexpectedly long: {:?}",
        t_mmap.elapsed()
    );
    assert!(vm.execute_entry(1, false, &empty).unwrap().error.is_none());

    // 2b. Cache miss refresh when target process maps memory directly (no Session invalidation):
    //     warm read_maps, trigger BIGBUF in child, and read immediately via readByte.
    assert_eq!(session.read_bytes(buf_addr, 1).unwrap(), vec![expected[0]]);
    let big: Value = serde_json::from_str(&target.send("BIGBUF")).unwrap();
    let boundary_hit = u64::from_str_radix(
        big["boundary_hit"]
            .as_str()
            .unwrap()
            .strip_prefix("0x")
            .unwrap(),
        16,
    )
    .unwrap();
    let big_syms = BTreeMap::from([("dyn_target".to_owned(), boundary_hit)]);
    let big_step = vm.execute_entry(1, true, &big_syms).unwrap();
    assert!(big_step.error.is_none(), "{:?}", big_step.error);
    assert_eq!(big_step.output, vec!["byte=94"]); // 0x5E == 94

    // 3. Exit detection: warm read_maps, stop the child (QUIT), and verify the very next
    //    readByte immediately fails with Closed (zero stale reads).
    assert_eq!(session.read_bytes(buf_addr, 1).unwrap(), vec![expected[0]]);
    target.quit();
    let after_exit = vm.execute_entry(2, true, &empty).unwrap();
    assert!(
        after_exit
            .error
            .as_deref()
            .is_some_and(|e| e.contains("Game no longer available")),
        "expected Closed error on first readByte after child exit, got {:?}",
        after_exit.error
    );
    let direct_err = session
        .read_bytes(buf_addr, 1)
        .expect_err("direct Session::read_bytes must fail with Closed after child exit");
    assert_eq!(
        direct_err.downcast_ref::<AccessError>(),
        Some(&AccessError::Closed),
        "unexpected error: {direct_err:#}"
    );

    drop(vm);
}

#[test]
fn shared_local_functions_work_in_persistent_vm_and_mixed_live_one_shot_writes() {
    let target = Target::start();
    let session = target.attach_writable();
    let counter_addr = target.fields["score"];

    // 1. PersistentLiveLua: `local function` before `[ENABLE]` stays in scope
    //    for both `[ENABLE]` and `[DISABLE]`.
    let ct_local = Table::parse(
        r#"<CheatTable><CheatEntries>
            <CheatEntry>
                <ID>1</ID>
                <Description>"Shared Local"</Description>
                <VariableType>Auto Assembler Script</VariableType>
                <AssemblerScript><![CDATA[{$lua}
if syntaxcheck then return end
local base = 10
local function calc(n) return base + n end
[ENABLE]
print('en='..calc(5))
[DISABLE]
print('dis='..calc(20))
]]></AssemblerScript>
            </CheatEntry>
        </CheatEntries></CheatTable>"#
            .to_owned(),
    )
    .unwrap();
    let vm = PersistentLiveLua::start(
        ct_local,
        session.clone(),
        WritePolicy::CodePatch,
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    let empty = BTreeMap::new();
    let on = vm.execute_entry(0, true, &empty).unwrap();
    assert!(on.error.is_none(), "{:?}", on.error);
    assert_eq!(on.output, ["en=15"]);
    let off = vm.execute_entry(0, false, &empty).unwrap();
    assert!(off.error.is_none(), "{:?}", off.error);
    assert_eq!(off.output, ["dis=30"]);
    drop(vm);

    // 2. One-shot live `run_lua_with_options`: mixed `{$lua}` + AA writing live memory
    //    and registering a symbol succeeds (and `local function` before `[ENABLE]` works!).
    let ct_mixed = Table::parse(format!(
        r#"<CheatTable><CheatEntries>
            <CheatEntry>
                <ID>1</ID>
                <Description>"Mixed Live OneShot"</Description>
                <VariableType>Auto Assembler Script</VariableType>
                <AssemblerScript><![CDATA[{{$lua}}
local function target_hex()
  return string.format('%X', 0x{counter_addr:X})
end
[ENABLE]
return target_hex()..':\nLiveCounter:\ndd #777\nregistersymbol(LiveCounter)\n'
[DISABLE]
return target_hex()..':\ndd #42\nunregistersymbol(LiveCounter)\n'
]]></AssemblerScript>
            </CheatEntry>
        </CheatEntries></CheatTable>"#
    ))
    .unwrap();
    let run = ct_mixed
        .run_lua_with_options(cheat_star::lua::Session {
            id: Some(1),
            live: Some(&session),
            phase: Some(true),
            extended_stdlib: true,
            timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        })
        .unwrap();
    assert!(run.writes.unwrap().operations >= 1);
    let val = u32::from_le_bytes(
        session
            .read_bytes(counter_addr, 4)
            .unwrap()
            .try_into()
            .unwrap(),
    );
    assert_eq!(val, 777);

    // Disable restores 42 cleanly.
    ct_mixed
        .run_lua_with_options(cheat_star::lua::Session {
            id: Some(1),
            live: Some(&session),
            phase: Some(false),
            extended_stdlib: true,
            timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        })
        .unwrap();
    let restored = u32::from_le_bytes(
        session
            .read_bytes(counter_addr, 4)
            .unwrap()
            .try_into()
            .unwrap(),
    );
    assert_eq!(restored, 42);

    target.quit();
}

#[test]
fn autonomous_worker_timers_fire_without_gui_pulse() {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    let target = Target::start();
    let session = target.attach_writable();
    let score_addr = target.fields["score"];
    session
        .write_bytes(score_addr, &100u32.to_le_bytes())
        .unwrap();

    let ct = Table::parse(format!(
        r#"<CheatTable><CheatEntries>
            <CheatEntry>
                <ID>1</ID>
                <Description>"Auto Timer"</Description>
                <VariableType>Auto Assembler Script</VariableType>
                <AssemblerScript><![CDATA[{{$lua}}
[ENABLE]
local t = createTimer(nil, true)
t.Interval = 25
t.OnTimer = function()
  local cur = readInteger(0x{score_addr:X})
  writeInteger(0x{score_addr:X}, cur + 1)
  print('tick')
end
_G.__auto_t = t
[DISABLE]
if _G.__auto_t then _G.__auto_t.destroy(); _G.__auto_t = nil end
]]></AssemblerScript>
            </CheatEntry>
        </CheatEntries></CheatTable>"#
    ))
    .unwrap();
    let vm = PersistentLiveLua::start(
        ct,
        session.clone(),
        WritePolicy::CodePatch,
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_cb = Arc::clone(&wakes);
    vm.enable_auto_timers(Duration::from_millis(20), move || {
        wakes_cb.fetch_add(1, Relaxed);
    })
    .unwrap();

    let on = vm.execute_entry(0, true, &BTreeMap::new()).unwrap();
    assert!(on.error.is_none(), "{:?}", on.error);
    assert_eq!(vm.active_timers(), 1);

    // Wait WITHOUT ever calling `vm.pulse_timers()` (simulates minimized/covered GUI).
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let cur = u32::from_le_bytes(
            session
                .read_bytes(score_addr, 4)
                .unwrap()
                .try_into()
                .unwrap(),
        );
        if cur >= 103 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timer did not tick autonomously (score={cur})"
        );
        thread::sleep(Duration::from_millis(15));
    }
    assert!(wakes.load(Relaxed) > 0);
    let reports = vm.take_auto_timer_reports();
    assert!(!reports.is_empty());
    assert!(reports.iter().any(|r| r.fired > 0));

    assert!(
        vm.execute_entry(0, false, &BTreeMap::new())
            .unwrap()
            .error
            .is_none()
    );
    drop(vm);
    target.quit();
}

#[test]
fn shared_lua_return_and_do_return_do_not_break_or_skip_enable() {
    // 1. Shared block ending with `return ''` separated by `{$asm}` (or directly before `[ENABLE]`)
    // 2. Shared block with `do return end` before `[ENABLE]` (must still execute `[ENABLE]`)
    // 3. Shared block with `local function` before `[ENABLE]` (must remain in scope)
    let xml = r#"<CheatTable><CheatEntries>
      <CheatEntry><ID>10</ID><Description>"ReturnWithAsm"</Description>
        <VariableType>Auto Assembler Script</VariableType>
        <AssemblerScript><![CDATA[{$lua}
return ''
{$asm}
[ENABLE]
{$lua}
print('enable_10')
[DISABLE]
{$lua}
print('disable_10')
]]></AssemblerScript>
      </CheatEntry>
      <CheatEntry><ID>11</ID><Description>"ReturnDirect"</Description>
        <VariableType>Auto Assembler Script</VariableType>
        <AssemblerScript><![CDATA[{$lua}
return ''
[ENABLE]
print('enable_11')
[DISABLE]
print('disable_11')
]]></AssemblerScript>
      </CheatEntry>
      <CheatEntry><ID>12</ID><Description>"DoReturnEnd"</Description>
        <VariableType>Auto Assembler Script</VariableType>
        <AssemblerScript><![CDATA[{$lua}
do return end
[ENABLE]
print('enable_12')
[DISABLE]
print('disable_12')
]]></AssemblerScript>
      </CheatEntry>
      <CheatEntry><ID>13</ID><Description>"SharedLocalFn"</Description>
        <VariableType>Auto Assembler Script</VariableType>
        <AssemblerScript><![CDATA[{$lua}
local function tag(s) return 'local_' .. s end
[ENABLE]
print(tag('on'))
[DISABLE]
print(tag('off'))
]]></AssemblerScript>
      </CheatEntry>
    </CheatEntries></CheatTable>"#;
    let table = Table::parse(xml.into()).unwrap();

    // Verify one-shot Lua runner for all 4 entries (enables then disables).
    for (id, expected_on, expected_off) in [
        (10u32, "enable_10", "disable_10"),
        (11u32, "enable_11", "disable_11"),
        (12u32, "enable_12", "disable_12"),
        (13u32, "local_on", "local_off"),
    ] {
        let rep = table.run_lua(Some(id)).unwrap();
        assert_eq!(rep.output, vec![expected_on, expected_off], "id={id}");
    }

    // Verify persistent live Lua VM for all 4 entries.
    let target = Target::start();
    let session = Arc::new(
        Process::by_pid(target.child.id())
            .unwrap()
            .attach_writable()
            .unwrap(),
    );
    let vm = PersistentLiveLua::start(
        table,
        session,
        WritePolicy::CodePatch,
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    for (idx, expected_on, expected_off) in [
        (0usize, "enable_10", "disable_10"),
        (1usize, "enable_11", "disable_11"),
        (2usize, "enable_12", "disable_12"),
        (3usize, "local_on", "local_off"),
    ] {
        let on = vm.execute_entry(idx, true, &BTreeMap::new()).unwrap();
        assert!(on.error.is_none(), "idx={idx}: {:?}", on.error);
        assert_eq!(on.output, vec![expected_on], "idx={idx}");
        let off = vm.execute_entry(idx, false, &BTreeMap::new()).unwrap();
        assert!(off.error.is_none(), "idx={idx}: {:?}", off.error);
        assert_eq!(off.output, vec![expected_off], "idx={idx}");
    }
    drop(vm);
    target.quit();
}

#[test]
fn early_return_in_one_block_does_not_skip_later_blocks_in_persistent_vm() {
    let target = Target::start();
    let table = Table::parse(
        r#"<CheatTable><CheatEntries><CheatEntry><ID>1</ID>
        <VariableType>Auto Assembler Script</VariableType>
        <AssemblerScript><![CDATA[{$lua}
local tag = 'one'
[ENABLE]
print(tag)
do return end
{$asm}
{$lua}
print('two')
{$asm}
[DISABLE]
{$lua}
print(tag..' off')
do return end
{$asm}
{$lua}
print('two off')
]]></AssemblerScript></CheatEntry></CheatEntries></CheatTable>"#
            .to_owned(),
    )
    .unwrap();
    let vm = PersistentLiveLua::start(
        table,
        target.attach_writable(),
        WritePolicy::CodePatch,
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    let on = vm.execute_entry(0, true, &BTreeMap::new()).unwrap();
    assert!(on.error.is_none(), "{:?}", on.error);
    assert_eq!(on.output, ["one", "two"]);
    let off = vm.execute_entry(0, false, &BTreeMap::new()).unwrap();
    assert!(off.error.is_none(), "{:?}", off.error);
    assert_eq!(off.output, ["one off", "two off"]);
}

#[test]
fn deleting_record_with_display_callback_keeps_other_display_values_working() {
    let target = Target::start();
    let table = Table::parse(
        r#"<CheatTable><CheatEntries>
        <CheatEntry><ID>1</ID><Description>"Temp"</Description><VariableType>4 Bytes</VariableType><Address>0</Address></CheatEntry>
        <CheatEntry><ID>2</ID><Description>"Kept"</Description><VariableType>4 Bytes</VariableType><Address>0</Address></CheatEntry>
        <CheatEntry><ID>3</ID><Description>"Run"</Description><VariableType>Auto Assembler Script</VariableType>
        <AssemblerScript><![CDATA[{$lua}
[ENABLE]
local temp = getMemoryRecordByID(1)
local kept = getMemoryRecordByID(2)
temp.OnGetDisplayValue = function() return true, 'temp-text' end
kept.OnGetDisplayValue = function() return true, 'kept-text' end
temp.delete()
[DISABLE]
]]></AssemblerScript></CheatEntry>
        </CheatEntries></CheatTable>"#
            .to_owned(),
    )
    .unwrap();
    let vm = PersistentLiveLua::start(
        table,
        target.attach_writable(),
        WritePolicy::CodePatch,
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    vm.enable_auto_timers(Duration::from_millis(20), || {})
        .unwrap();
    let on = vm.execute_entry(2, true, &BTreeMap::new()).unwrap();
    assert!(on.error.is_none(), "{:?}", on.error);
    let deadline = Instant::now() + Duration::from_secs(3);
    while vm.display_value(1).as_deref() != Some("kept-text") {
        assert!(Instant::now() < deadline, "got {:?}", vm.display_value(1));
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(vm.display_value(0), None);
}
