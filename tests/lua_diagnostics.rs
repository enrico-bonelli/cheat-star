use cheat_star::{
    Table,
    lua::{RecordSelector, Responses, Run, Session},
};

fn table(init: &str, root: &str, child: &str) -> Table {
    let entry = |body: &str| {
        format!(
            r#"<CheatEntry><ID>41</ID><AssemblerScript><![CDATA[[ENABLE]
{{$lua}}
{body}]]></AssemblerScript>
<Hotkeys><Hotkey><ID>0</ID><Action>Activate</Action><Keys><Key>112</Key></Keys></Hotkey></Hotkeys></CheatEntry>"#
        )
    };
    Table::parse(format!("<CheatTable><CheatEntries>{}{}</CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>",entry(root),entry(child))).unwrap()
}

fn run(t: &Table, responses: Option<&Responses>) -> anyhow::Result<Run> {
    t.run_lua_selected(Session {
        id: Some("41@0".parse::<RecordSelector>()?),
        allowed: &["41@1".parse()?],
        advance_ms: 10,
        responses,
        ..Session::default()
    })
}

fn failure(t: &Table) -> String {
    run(t, None).unwrap_err().to_string()
}

fn ordered(message: &str, parts: &[&str]) {
    let mut rest = message;
    for part in parts {
        (_, rest) = rest
            .split_once(part)
            .unwrap_or_else(|| panic!("missing {part:?} in {message}"));
    }
}

const START: &str = "AddressList[1].Active=true";

#[test]
fn timer_to_hotkey_uses_installers_and_dispatch_time() {
    let t = table(
        "t=createTimer(nil,false)",
        "AddressList[1].Active=true; t.Interval=7; t.OnTimer=function() keyDown(VK_F1) end; t.Enabled=true",
        "createHotkey(function() sleep(4); error('key failed') end,VK_F1)",
    );
    ordered(
        &failure(&t),
        &[
            "Timer #1 at 7 ms",
            "OnTimer (Record #41@0 Enable block at line 3)",
            "Hotkey #1 at 7 ms",
            "OnHotkey (Record #41@1 Enable block at line 3)",
            "key failed",
        ],
    );
}

#[test]
fn failed_release_keeps_original_before_notification_error() {
    let t = table(
        "function onMemRecPostExecute(r,wanted,ok) if not ok and r.Active then error('post failed') end end",
        START,
        "print('active')\n[DISABLE]\n{$lua}\nerror('first problem')",
    );
    ordered(
        &failure(&t),
        &[
            "Cleanup Record #41@1 Disable",
            "Disable block at line 6",
            "first problem",
            "Also failed",
            "onMemRecPostExecute",
            "post failed",
        ],
    );
}

#[test]
fn nested_transition_reports_hook_and_both_causes() {
    let t = table(
        "function onMemRecPostExecute(r,wanted,ok) if not ok and r==AddressList[0] then error('outer post') end end",
        "AddressList[1].OnActivate=function(r) r.OnActivate=nil; error('child veto error') end; AddressList[1].Active=true",
        "print('never')",
    );
    let e = failure(&t);
    ordered(
        &e,
        &[
            "Record #41@0 Enable",
            "Record #41@1 Enable",
            "OnActivate before (Record #41@0 Enable block at line 3)",
            "child veto error",
            "onMemRecPostExecute",
            "outer post",
        ],
    );
    assert_eq!(e.matches("child veto error").count(), 1);
}

#[test]
fn release_distinguishes_before_after_and_veto() {
    for stage in ["before", "after"] {
        let t = table(
            "",
            START,
            &format!(
                "memrec.OnDeactivate=function(r,b) if b=={} then error('stop failed') end return true end",
                stage == "before"
            ),
        );
        ordered(
            &failure(&t),
            &[
                "Cleanup Record #41@1 Disable",
                &format!("OnDeactivate {stage}"),
                "stop failed",
            ],
        );
    }
    let t = table("", START, "memrec.OnDeactivate=function() return false end");
    ordered(
        &failure(&t),
        &["Cleanup vetoed", "41@1", "OnDeactivate before"],
    );
}

#[test]
fn xml_hotkey_distinguishes_target_from_handler() {
    for event in ["OnHotkey", "OnPostHotkey"] {
        let t = table(
            "",
            &format!(
                "AddressList[1].Hotkey[0].{event}=function() sleep(2); error('binding failed') end; keyDown(VK_F1)"
            ),
            "print('child')",
        );
        let e = t
            .run_lua_selected(Session {
                id: Some("41@0".parse().unwrap()),
                hotkeys: &["41@1".parse().unwrap()],
                ..Session::default()
            })
            .unwrap_err()
            .to_string();
        ordered(
            &e,
            &[
                "Record #41 hotkey #0 [41@1] at 0 ms",
                event,
                "Record #41@0 Enable block at line 3",
                "binding failed",
            ],
        );
    }
}

#[test]
fn caught_failure_in_timer_cannot_be_replaced_by_later_error() {
    let t = table(
        "",
        "createTimer(2,function() pcall(function() AddressList[1].Active=true end); error('later error') end)",
        "error('original error')",
    );
    let e = failure(&t);
    ordered(
        &e,
        &[
            "Timer #1 at 2 ms",
            "OnTimer (Record #41@0",
            "Record #41@1 Enable",
            "original error",
        ],
    );
    assert!(!e.contains("later error"), "{e}");
}

#[test]
fn pump_preserves_first_failure_even_when_caught_twice() {
    let t = table(
        "createTimer(1,function() error('first tick') end)",
        "sleep(1); pcall(processMessages); pcall(processMessages); error('last error')",
        "print('unused')",
    );
    let e = failure(&t);
    ordered(
        &e,
        &[
            "Record #41@0 Enable",
            "Timer #1 at 1 ms",
            "OnTimer (Table block at line 1)",
            "first tick",
        ],
    );
    assert_eq!(e.matches("first tick").count(), 1);
}

#[test]
fn component_errors_are_still_recoverable() {
    let t = table(
        "b=createButton(MainForm)",
        "AddressList[1].Active=true; local ok,err=pcall(b.doClick); assert(not ok); print(err)",
        "b.OnClick=function() error('click failed') end",
    );
    let r = run(&t, None).unwrap();
    ordered(
        &r.output[0],
        &["OnClick", "Record #41@1 Enable", "click failed"],
    );
}

#[test]
fn syntax_error_identifies_duplicate_before_initializer() {
    let t = table("error('initializer ran')", START, "local bad =");
    let e = failure(&t);
    ordered(&e, &["Record #41@1", "Enable block at line 3"]);
    assert!(!e.contains("initializer ran"), "{e}");
}

#[test]
fn failed_dispatch_does_not_leak_into_next_session() {
    let t = table(
        "",
        START,
        "assert(not isKeyPressed(VK_F1)); createHotkey(function() error('replay failed') end,VK_F1); print('ready')",
    );
    let keys = Responses::parse(br#"{"keys":[{"at_ms":2,"key":112,"down":true}]}"#).unwrap();
    let fail = || run(&t, Some(&keys)).unwrap_err().to_string();
    let first = fail();
    ordered(
        &first,
        &["Hotkey #1 at 2 ms", "Record #41@1", "replay failed"],
    );
    let clean = run(&t, None).unwrap();
    assert_eq!(clean.output, ["ready"]);
    assert_eq!(clean.keyboard.unwrap().callbacks, 0);
    assert_eq!(first, fail());
}

#[test]
fn transition_hook_preserves_nested_hotkey_origin() {
    for hook in ["onMemRecPreExecute", "onMemRecPostExecute"] {
        let t = table(
            "",
            &format!(
                r#"
createHotkey(function() error('hook key failed') end,VK_F1)
function {hook}(r,wanted)
  if r==AddressList[1] and wanted then keyDown(VK_F1) end
end
AddressList[1].Active=true"#
            ),
            "print('child')",
        );
        ordered(
            &failure(&t),
            &[
                "Record #41@1 Enable",
                hook,
                "Record #41@0 Enable",
                "Hotkey #1 at 0 ms",
                "hook key failed",
            ],
        );
    }
}

#[test]
fn failed_release_and_its_hooks_expire_after_the_run() {
    let t = table(
        "",
        START,
        r#"createTimer(5,function() fail=true end)
[DISABLE]
{$lua}
if fail then error('release failed') end
print('clean')"#,
    );
    let e = failure(&t);
    ordered(&e, &["Cleanup Record #41@1 Disable", "release failed"]);
    let clean = t
        .run_lua_selected(Session {
            id: Some("41@0".parse().unwrap()),
            allowed: &["41@1".parse().unwrap()],
            advance_ms: 4,
            ..Session::default()
        })
        .unwrap();
    assert_eq!(clean.output, ["clean"]);
    assert_eq!(clean.timers.unwrap().callbacks, 0);
    assert_eq!(failure(&t), e);
}
