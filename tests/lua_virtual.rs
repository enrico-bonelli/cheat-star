use cheat_star::{
    Table,
    lua::{Availability, Responses},
};
use std::{fs, process::Command};

fn table(init: &str, record: &str) -> Table {
    Table::parse(format!(
        r#"<CheatTable><CheatEntries>
    <CheatEntry><ID>41</ID><AssemblerScript><![CDATA[{record}]]></AssemblerScript></CheatEntry>
    </CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"#
    ))
    .unwrap()
}

#[test]
fn components_are_local_and_events_observe_the_sender() {
    let t = table(
        r#"
assert(MainForm==GetMainForm() and getMainForm().Panel4.Visible)
assert(MainForm.getControl(0)==MainForm.Splitter1)
MainForm.Panel4.Visible=false
local root=MainForm.Menu.Items
local item=createMenuItem(root)
root.add(item)
assert(root.Count==1 and root[0]==item)
local f=createForm(false)
local p=createPanel(f)
local b=CreateButton(p)
local label=createLabel(p)
local edit=createEdit(p)
local memo=createMemo(p)
local bar=createProgressBar(p)
assert(f.ControlCount==1 and p.ComponentCount==5 and p:getComponent(0)==b)
b.Name='go'
assert(p.findComponent('go')==b and b.Owner==p and b.Parent==p)
label.Font.Size=15
memo.Lines.Text='first'
memo.Lines.add('second')
assert(memo.Text=='first\nsecond\n')
edit.OnChange=function(sender) label.Caption=sender.Text end
f.OnShow=function(sender) assert(sender==f) print('shown') end
b.OnClick=function(sender) assert(sender==b) edit.Text='hello' bar.Position=50 end
f.show()
b:doClick()
b.Enabled=false
b.click()
edit.setFocus()
edit.SelectAll()
assert(edit.SelLength==5 and edit.Focused and label.Caption=='hello' and bar.Position==50)
f.OnClose=function(sender) return caNone end
f.close()
assert(f.Visible)
local lines=memo.Lines
f.OnClose=function(sender) return caFree end
f:close()
assert(not pcall(function() b.click() end))
assert(not pcall(function() lines.add('closed') end))
item.destroy()
assert(root.Count==0)
"#,
        "",
    );
    for _ in 0..2 {
        let run = t.run_lua(None).unwrap();
        assert_eq!(run.output, ["shown"]);
        let stats = run.virtual_ui.unwrap();
        assert_eq!((stats.components, stats.events), (8, 5));
    }
}

#[test]
fn timer_and_control_callbacks_restore_record_aliases_and_destroy_cancels_timers() {
    let t = table(
        r#"
local f=createForm()
local doomed=createTimer(f)
doomed.Interval=1
doomed.OnTimer=function() error('late') end
assert(doomed.Owner==f)
f.destroy()
assert(not pcall(function() return doomed.Enabled end))
assert(not pcall(function() createTimer(f) end))
button=createButton(getMainForm())
local t=createTimer(MainForm)
t.Interval=5
t.OnTimer=function(sender)
  assert(memrec==nil)
  button.doClick()
  assert(memrec==nil and getAddressSafe('whereTo')==nil)
  sender.destroy()
end
"#,
        r#"[ENABLE]
define(whereTo,1100)
{$lua}
button.OnClick=function(sender) assert(sender==button) print(memrec.ID,getAddress('whereTo')) end
{$asm}
[DISABLE]
define(whereTo,1400)
{$lua}
button.click()
print(getAddress('whereTo'))
"#,
    );
    let r = t.run_lua_for(Some(41), None, &[], 10).unwrap();
    assert_eq!(r.output, ["41\t4352", "41\t4352", "5120"]);
    assert_eq!(r.timers.unwrap().callbacks, 1);
    assert_eq!(r.virtual_ui.unwrap().events, 2);
}

#[test]
fn dialogs_default_to_no_consent_and_the_clipboard_is_fresh() {
    let t = table(
        r#"
assert(io==nil and os==nil and host==nil and responses==nil and virtuals==nil)
assert(readFromClipboard()=='')
WriteToClipboard('αβ')
assert(ReadFromClipboard()=='αβ')
assert(inputQuery('Title','Prompt','default')==nil)
assert(messageDialog('Confirm?',mtConfirmation,mbYes,mbNo)==mrNo)
assert(messageDialog('Title','Confirm?',mtWarning,mbYes,mbCancel)==mrCancel)
assert(messageDialog('Title')==mrCancel)
local i,text=showSelectionList('Title','Pick',createStringList(),false)
assert(i==-1 and text=='')
local d=createOpenDialog()
assert(not d.execute() and d.FileName=='')
d.destroy()
assert(not pcall(function() d.execute() end))
"#,
        "",
    );
    for _ in 0..2 {
        let r = t.run_lua(None).unwrap();
        assert_eq!(r.virtual_ui.unwrap().dialogs, 6);
    }
}

#[test]
fn scripted_replies_are_ordered_per_run_and_paths_are_only_strings() {
    let t = table(
        r#"
assert(readFromClipboard()=='seed')
writeToClipboard(inputQuery('Title','Value','initial'))
assert(messageDialog('Title','Go?',mtConfirmation,mbYes,mbNo)==mrYes)
local list=createStringList()
list.add('A')
list.add('B')
local i,text=showSelectionList('Title','Pick',list)
assert(i==1 and text=='B')
local op=createOpenDialog()
local sv=CreateSaveDialog(MainForm)
assert(op.execute() and op.FileName=='in.dat')
assert(sv.execute() and sv.FileName=='out.dat')
assert(inputQuery('Title','Prompt','unused')==nil)
print(readFromClipboard(),text)
"#,
        "",
    );
    let input=Responses::parse(br#"{"clipboard":"seed","dialogs":[{"input":"alpha"},{"message":"yes"},{"selection":1},{"open":"in.dat"},{"save":"out.dat"},"cancel"]}"#).unwrap();
    for _ in 0..2 {
        let run = t
            .run_lua_session(None, None, &[], 0, false, Some(&input))
            .unwrap();
        assert_eq!(run.output, ["alpha\tB"]);
        let v = run.virtual_ui.unwrap();
        assert_eq!((v.dialogs, v.clipboard_writes), (6, 1));
    }
}

#[test]
fn invalid_or_extra_replies_are_reported_even_inside_pcall() {
    for (init, json, why) in [
        ("pcall(inputQuery)", "{}", "missing input"),
        (
            "pcall(inputQuery)",
            r#"{"dialogs":[{"save":"x"}]}"#,
            "expected input",
        ),
        ("print(0)", r#"{"dialogs":["cancel"]}"#, "Unused"),
        (
            "messageDialog('x',mtError,mbOK)",
            r#"{"dialogs":[{"message":"yes"}]}"#,
            "not offered",
        ),
        (
            "showSelectionList('x','y',createStringList())",
            r#"{"dialogs":[{"selection":0}]}"#,
            "out of range",
        ),
    ] {
        let input = Responses::parse(json.as_bytes()).unwrap();
        let err = table(init, "")
            .run_lua_session(None, None, &[], 0, false, Some(&input))
            .unwrap_err();
        assert!(err.to_string().contains(why), "{err:#}");
    }
    assert!(Responses::parse(br#"{"unknown":true}"#).is_err());
    assert!(Responses::parse(br#"{"dialogs":[{"selection":-1}]}"#).is_err());
    assert!(Responses::parse(&vec![b' '; 1024 * 1024 + 1]).is_err());
    assert!(
        Responses::parse(
            format!(r#"{{"dialogs":[{}]}}"#, vec!["\"cancel\""; 257].join(",")).as_bytes()
        )
        .is_err()
    );
}

#[test]
fn component_limits_cycles_and_foreign_handles_fail_closed() {
    for (init, msg) in [
        ("for i=1,513 do createForm() end", "creation limit"),
        (
            "local p=createForm() for i=1,32 do p=createPanel(p) end",
            "depth limit",
        ),
        ("local f=createForm() f.Parent=createButton(f)", "Cyclic"),
        ("createButton({})", "Invalid"),
        ("MainForm.destroy()", "Cannot destroy"),
        (
            "local b=createButton() b.OnClick=function() b.click() end b.click()",
            "Recursive",
        ),
        (
            "writeToClipboard(string.rep('x',1024*1024+1))",
            "clipboard text",
        ),
        ("for i=1,257 do inputQuery() end", "dialog limit"),
    ] {
        let err = table(init, "").run_lua(None).unwrap_err();
        assert!(err.to_string().contains(msg), "{err:#}");
    }
}

#[test]
fn catalog_distinguishes_virtual_functions_and_never_runs_scripts() {
    let t = table(
        "error('must not run') GetMainForm() createForm() createLabel() InputQuery() readFromClipboard() missing()",
        "",
    );
    let audit = t.audit_lua().unwrap();
    assert_eq!(
        (audit.calls, audit.virtual_calls, audit.unresolved_calls),
        (7, 5, 1)
    );
    assert_eq!(
        audit
            .globals
            .iter()
            .filter(|g| g.availability == Availability::Virtual)
            .count(),
        5
    );
}

#[test]
fn cli_response_option_is_explicit_and_never_creates_the_chosen_file() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("input.CT");
    let input = dir.path().join("replies.json");
    let t = table(
        "local s=createSaveDialog() if s.execute() then print(s.FileName) end",
        "",
    );
    fs::write(&script, t.to_xml().unwrap()).unwrap();
    fs::write(&input, r#"{"dialogs":[{"save":"test.out"}]}"#).unwrap();
    let run = |opts: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cheat-star"))
            .current_dir(dir.path())
            .args(["--run-lua", "input.CT"])
            .args(opts)
            .output()
            .unwrap()
    };
    let out = run(&["--responses", "replies.json"]);
    assert!(out.status.success(), "{:?}", out.stderr);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["output"][0], "test.out");
    assert_eq!(json["virtual_ui"]["dialogs"], 1);
    assert!(!dir.path().join("test.out").exists());
    assert_eq!(run(&["--responses"]).status.code(), Some(2));
    assert_eq!(
        run(&["--responses", "replies.json", "--responses", "replies.json"])
            .status
            .code(),
        Some(2)
    );
    fs::write(input, "not valid").unwrap();
    assert_eq!(run(&["--responses", "replies.json"]).status.code(), Some(1));
}

#[test]
fn callback_failures_restore_the_callers_context_and_can_be_retried() {
    let t = table(
        r#"
local btn=createButton()
btn.OnClick=function()
  assert(memrec==nil and getAddressSafe('whereTo')==nil)
  error('callback failed')
end
invokeTest=function()
  local ok,err=pcall(btn.doClick)
  assert(not ok and err:find('callback failed'))
end"#,
        r#"[ENABLE]
define(whereTo,1100)
{$lua}
invokeTest()
invokeTest()
print(memrec.ID,getAddress('whereTo'))
"#,
    );
    let r = t.run_lua(Some(41)).unwrap();
    assert_eq!(r.output, ["41\t4352"]);
    assert_eq!(r.virtual_ui.unwrap().events, 2);
}

#[test]
fn batch_keeps_virtual_call_counts_separate_from_missing_names() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star"));
    cmd.arg("--audit-lua");
    for (name, script) in [
        ("a", "getMainForm() missing()"),
        ("b", "getMainForm() createForm(false)"),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, table(script, "").to_xml().unwrap()).unwrap();
        cmd.arg(path);
    }
    let out = cmd.output().unwrap();
    assert!(out.status.success());
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["unresolved_calls"], 1);
    assert_eq!(json["virtual_calls"], 3);
    assert_eq!(json["virtual_globals"]["getMainForm"], 2);
    assert_eq!(json["tables"][1]["virtual_calls"], 2);
}
