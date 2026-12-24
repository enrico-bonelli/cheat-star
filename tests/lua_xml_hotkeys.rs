use cheat_star::{
    Table,
    lua::{Responses, Session},
    scan::MemoryImage,
};
fn demo() -> MemoryImage {
    MemoryImage::parse(include_bytes!("../examples/tour.json")).unwrap()
}
fn binding(id: u32, key: u8, action: &str, value: &str) -> String {
    format!(
        "<Hotkey><ID>{id}</ID><Keys><Key>{key}</Key></Keys><Action>{action}</Action><Value>{value}</Value></Hotkey>"
    )
}
fn script(source: &str) -> String {
    format!(
        "<VariableType>Auto Assembler Script</VariableType><AssemblerScript><![CDATA[{source}]]></AssemblerScript>"
    )
}
fn fixture(body: &str, keys: &str, init: &str) -> Table {
    let init = if init.is_empty() {
        String::new()
    } else {
        format!("<LuaScript><![CDATA[{init}]]></LuaScript>")
    };
    Table::parse(format!("<CheatTable><CheatEntries><CheatEntry><ID>41</ID>{body}<Hotkeys>{keys}</Hotkeys></CheatEntry></CheatEntries>{init}</CheatTable>")).unwrap()
}
fn options() -> Session<'static> {
    Session {
        hotkeys: &[41],
        ..Session::default()
    }
}
const SIMPLE: &str =
    "[ENABLE]\n{$lua}\nprint('on',memrec.ID)\n[DISABLE]\n{$lua}\nprint('off',memrec.ID)";
const BYTE: &str = "<VariableType>Byte</VariableType><Address>1100</Address>";
#[test]
fn explicit_xml_permission_is_separate_from_active_and_generic_callbacks() {
    let key = binding(1, 112, "Toggle Activation", "");
    let t = fixture(
        &script(SIMPLE),
        &key,
        r#"
local r=getMemoryRecordByID(41)
local h=r.Hotkey[0]
assert(not pcall(function() r.Active=true end))
if h.Active then
  assert(h.Action==mrhToggleActivation)
  h.OnHotkey=function(sender) assert(sender==h) print("pre",r.Active) end
  h.OnPostHotkey=function(sender) print("post",sender.Owner.Active) end
end
createHotkey(function() print("generic",r.Active) end,VK_F1)
keyDown(VK_F1)
keyUp(VK_F1)
sleep(10)
keyDown(VK_F1)
keyUp(VK_F1)
sleep(90)
keyDown(VK_F1)
"#,
    );
    let run = t.run_lua(None).unwrap();
    assert_eq!(run.output, ["generic\tfalse", "generic\tfalse"]);
    assert!(run.dependencies.is_empty());
    let run = t.run_lua_with_options(options()).unwrap();
    assert_eq!(
        run.output,
        [
            "pre\tfalse",
            "on\t41",
            "post\ttrue",
            "generic\ttrue",
            "pre\ttrue",
            "off\t41",
            "post\tfalse",
            "generic\tfalse"
        ]
    );
    assert_eq!(run.dependencies.len(), 2);
    let k = run.keyboard.unwrap();
    assert_eq!((k.record_actions, k.suppressed, k.callbacks), (2, 2, 2));
}
#[test]
fn standalone_activation_replay_cleans_up_and_cancels_child_timers() {
    let source = r#"[ENABLE]
define(LocalName,#19)
{$lua}
createTimer(2,function() print('tick',getAddress('LocalName'),memrec.ID) end)
createTimer(8,function() error('late') end)
[DISABLE]
{$lua}
print('off',getTickCount())"#;
    let keys = binding(0, 112, "Activate", "") + &binding(1, 113, "Deactivate", "");
    let t = fixture(&script(source), &keys, "");
    let events = Responses::parse(
        br#"{"keys":[{"at_ms":0,"key":112,"down":true},{"at_ms":5,"key":113,"down":true}]}"#,
    )
    .unwrap();
    let run = t
        .run_lua_with_options(Session {
            advance_ms: 10,
            responses: Some(&events),
            ..options()
        })
        .unwrap();
    assert_eq!(run.output, ["tick\t19\t41", "off\t5"]);
    assert!(!run.dependencies[1].cleanup);
    let events = Responses::parse(br#"{"keys":[{"at_ms":0,"key":112,"down":true}]}"#).unwrap();
    let run = t
        .run_lua_with_options(Session {
            responses: Some(&events),
            ..options()
        })
        .unwrap();
    assert_eq!(run.output, ["off\t0"]);
    assert!(run.dependencies[1].cleanup);
}
#[test]
fn manual_action_respects_disabled_handlers_and_veto() {
    let t = fixture(
        &script(SIMPLE),
        &binding(1, 10, "Activate", ""),
        r#"
local r=getMemoryRecordByID(41)
local h=r.getHotkeyByID(1)
h.Active=false
h:doHotkey()
h.Active=true
r.OnActivate=function(_,before) if before then return false end end
h.OnPostHotkey=function() error('veto ignored') end
h.doHotkey()
assert(not r.Active)
r.OnActivate=nil
h.OnPostHotkey=nil
h:doHotkey()
"#,
    );
    let run = t.run_lua_with_options(options()).unwrap();
    assert_eq!(run.output, ["on\t41", "off\t41"]);
    assert_eq!(run.keyboard.unwrap().record_actions, 2);
}
#[test]
fn value_actions_update_the_private_image_only_and_copies_are_unarmed() {
    let keys = binding(0, 65, "Set Value", "120")
        + &binding(1, 66, "Increase Value", "10")
        + &binding(2, 67, "Decrease Value", "30");
    let t = fixture(
        BYTE,
        &keys,
        r#"
local r=getMemoryRecordByID(41)
local copy=r.duplicate(false)
assert(copy.Hotkey[0].doHotkey==nil and r.NumericalValue==100)
r.Hotkey[0].OnPostHotkey=function() print(r.Value) end
keyDown(VK_A)
r.Hotkey[1].doHotkey()
print(r.Value)
keyDown(VK_C)
print(r.Value)
r.delete()
keyUp(VK_A)
sleep(200)
keyDown(VK_A)
"#,
    );
    let image = demo();
    let before = t.to_xml().unwrap();
    let error = t
        .run_lua_with_options(Session {
            image: Some(&image),
            ..options()
        })
        .unwrap_err()
        .to_string();
    assert!(error.contains("--simulate-writes"), "{error}");
    for _ in 0..2 {
        let run = t
            .run_lua_with_options(Session {
                image: Some(&image),
                simulate: true,
                ..options()
            })
            .unwrap();
        assert_eq!(run.output, ["120", "130", "100"]);
        let w = run.writes.unwrap();
        assert_eq!((w.operations, w.bytes), (3, 3));
    }
    assert_eq!(before, t.to_xml().unwrap());
}
#[test]
fn checked_arithmetic_and_address_resolution() {
    let image = demo();
    for (body, action, value, expected) in [
        (
            "<VariableType>Float</VariableType><Address>3020</Address>",
            "Increase Value",
            "0.25",
            "1.75",
        ),
        (
            "<VariableType>Byte</VariableType><Address>1100</Address><ShowAsHex>1</ShowAsHex>",
            "Set Value",
            "FF",
            "FF",
        ),
        (
            "<VariableType>4 Bytes</VariableType><Address>1128</Address><Offsets><Offset>20</Offset><Offset>8</Offset></Offsets>",
            "Set Value",
            "123",
            "123",
        ),
    ] {
        let t = fixture(
            body,
            &binding(0, 65, action, value),
            "keyDown(65) print(getMemoryRecordByID(41).Value)",
        );
        let run = t
            .run_lua_with_options(Session {
                image: Some(&image),
                simulate: true,
                ..options()
            })
            .unwrap();
        assert_eq!(run.output, [expected]);
    }
    let t = fixture(
        BYTE,
        &binding(0, 65, "Increase Value", "156"),
        "pcall(keyDown,65)",
    );
    let err = t
        .run_lua_with_options(Session {
            image: Some(&image),
            simulate: true,
            ..options()
        })
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("Record #41 hotkey #0") && err.contains("Invalid value"),
        "{err}"
    );
}
#[test]
fn malformed_or_unsupported_requests_fail_before_initializer() {
    for (body, key, ids, reason) in [
        (
            script(SIMPLE),
            binding(1, 0, "Activate", ""),
            vec![41],
            "key combination",
        ),
        (
            script(SIMPLE),
            binding(1, 65, "Unknown", ""),
            vec![41],
            "Unsupported XML",
        ),
        (
            script(SIMPLE),
            binding(1, 65, "Activate", ""),
            vec![41, 41],
            "Duplicate",
        ),
        (
            script(SIMPLE),
            binding(1, 65, "Activate", ""),
            vec![42],
            "not found",
        ),
        (
            script("[ENABLE]\ndb AA\n{$lua}\nprint(0)"),
            binding(0, 65, "Activate", ""),
            vec![41],
            "--check-aa",
        ),
        (
            BYTE.to_owned(),
            binding(1, 65, "Activate", ""),
            vec![41],
            "Activation requires",
        ),
    ] {
        let t = fixture(&body, &key, "error('initializer ran')");
        let error = t
            .run_lua_with_options(Session {
                hotkeys: &ids,
                ..Session::default()
            })
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(reason) && !error.contains("initializer ran"),
            "{error}"
        );
    }
}
#[test]
fn mixed_checks_run_in_order_and_observe_prior_simulated_writes() {
    let image = demo();
    let source = r#"define(BaseValue,"demo"+100)
[ENABLE]
assert(BaseValue,6? ?0 ?? 00)
{$lua}
assert(writeInteger('BaseValue',300))
print('first')
{$asm}
assert(BaseValue,2C 01 00 00)
{$lua}
print('second')
{$asm}
[DISABLE]
assert(BaseValue,2C 01 00 00)
{$lua}
print('last')"#;
    let t = fixture(
        &script(source),
        &binding(0, 65, "Activate", ""),
        "keyDown(65)",
    );
    let run = t
        .run_lua_with_options(Session {
            image: Some(&image),
            simulate: true,
            ..options()
        })
        .unwrap();
    assert_eq!(run.output, ["first", "second", "last"]);
    assert_eq!(run.chunks, 4);
    let t = fixture(
        &script(&source.replace("2C 01 00 00", "2C 02 00 00")),
        &binding(0, 65, "Activate", ""),
        "keyDown(65)",
    );
    let err = t
        .run_lua_with_options(Session {
            image: Some(&image),
            simulate: true,
            ..options()
        })
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("Enable AA assert at line 8") && err.contains("mismatch at 1100 + 1"),
        "{err}"
    );
}
#[test]
fn assertion_preflight_and_execution_reject_incomplete_checks() {
    let image = demo();
    for (line, reason) in [
        ("assert(1100,ZZ)", "invalid_pattern"),
        ("assert(1100,01,02)", "bad_assert"),
        ("assert(1100,64 00 00 00 00)", "Missing bytes"),
        ("assert(1100,00)", "mismatch"),
    ] {
        let t = fixture(
            &script(&format!("[ENABLE]\n{line}\n{{$lua}}\nerror('ran')")),
            "",
            "",
        );
        let err = t
            .run_lua_with_image(Some(41), Some(&image))
            .unwrap_err()
            .to_string();
        assert!(err.contains(reason) && !err.contains("ran"), "{err}");
    }
    let t = fixture(
        &script("[ENABLE]\nassert(1100,64)\n{$lua}\nprint(1)"),
        "",
        "error('ran')",
    );
    assert!(
        t.run_lua(Some(41))
            .unwrap_err()
            .to_string()
            .contains("--memory")
    );
}

#[test]
fn nested_dependency_and_event_handlers_restore_aliases_and_expire_on_deactivation() {
    let source = r#"[ENABLE]
define(LocalName,#10)
{$lua}
local child=getMemoryRecordByID(42)
child.Active=true
assert(memrec.ID==41 and getAddress('LocalName')==10)
local h=memrec.Hotkey[0]
h.OnPostHotkey=function(sender)
  assert(sender.Owner==memrec and getAddress('LocalName')==10)
  print('post',memrec.ID)
end
{$asm}
[DISABLE]
assert(1100,64)
{$lua}
print('closing',memrec.ID)"#;
    let child = r#"[ENABLE]
define(LocalName,#42)
{$lua}
print('child',getAddress('LocalName'))
[DISABLE]
{$lua}
print('closing',memrec.ID)"#;
    let t=Table::parse(format!(r#"<CheatTable><CheatEntries>
    <CheatEntry><ID>41</ID>{}<Hotkeys>{}</Hotkeys></CheatEntry>
    <CheatEntry><ID>42</ID>{}</CheatEntry></CheatEntries>
    <LuaScript>local h=getMemoryRecordByID(41).Hotkey[0] h.doHotkey() h.doHotkey() assert(h.OnPostHotkey==nil)</LuaScript></CheatTable>"#,script(source),binding(0,65,"Toggle Activation",""),script(child))).unwrap();
    let image = demo();
    let run = t
        .run_lua_with_options(Session {
            image: Some(&image),
            allowed: &[42],
            ..options()
        })
        .unwrap();
    assert_eq!(
        run.output,
        ["child\t42", "post\t41", "closing\t41", "closing\t42"]
    );
    assert_eq!(run.dependencies[0].caller_id, Some(41));
    assert!(run.dependencies[3].cleanup);
}
#[test]
fn conflicting_authorizations_and_duplicate_ids_are_rejected() {
    let t = fixture(
        &script(SIMPLE),
        &binding(0, 65, "Activate", ""),
        "error('ran')",
    );
    let err = t
        .run_lua_with_options(Session {
            id: Some(41),
            ..options()
        })
        .unwrap_err()
        .to_string();
    assert!(err.contains("root record"), "{err}");
    let xml = t.to_xml().unwrap().replace(
        "</CheatEntries>",
        "<CheatEntry><ID>41</ID></CheatEntry></CheatEntries>",
    );
    let err = Table::parse(xml)
        .unwrap()
        .run_lua_with_options(options())
        .unwrap_err()
        .to_string();
    assert!(err.contains("Ambiguous record ID"), "{err}");
}

#[test]
fn signed_hex_hotkeys_use_raw_bits_and_accept_uppercase_prefix() {
    let body = format!("{BYTE}<ShowAsSigned>1</ShowAsSigned><ShowAsHex>1</ShowAsHex>");
    for raw in ["FF", "0XFF", "$FF", "0xff", "100", "0x0xFF"] {
        let t = fixture(
            &body,
            &binding(0, 112, "Set Value", raw),
            "keyDown(VK_F1) assert(readByte(0x1100)==255 and AddressList[0].NumericalValue==-1)",
        );
        let result = t.run_lua_with_options(Session {
            image: Some(&demo()),
            simulate: true,
            ..options()
        });
        if matches!(raw, "100" | "0x0xFF") {
            assert!(result.is_err());
        } else {
            result.unwrap();
        }
    }
}
