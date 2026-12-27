//! Windows of table Lua, driven the way the desktop does.
#![cfg(target_os = "linux")]
use cheat_star::{
    Table,
    lua::{Control, ControlKind, FormAction, FormHost, PersistentLiveLua, ui_channel},
    scan::{Process, WritePolicy},
};
use std::{
    process::{Child, Command},
    sync::Arc,
    time::{Duration, Instant},
};

struct Desktop {
    child: Child,
    vm: PersistentLiveLua,
    forms: Arc<FormHost>,
}

impl Desktop {
    fn start(script: &str) -> Self {
        let child = Command::new("sleep").arg("30").spawn().unwrap();
        let mut list = Process::list().unwrap().into_iter();
        let process = list.find(|p| p.pid == child.id()).unwrap();
        let session = Arc::new(process.attach_writable().unwrap());
        let table = Table::parse(format!(
            "<CheatTable><LuaScript><![CDATA[{script}]]></LuaScript></CheatTable>"
        ))
        .unwrap();
        let (bridge, prompts) = ui_channel(None);
        let forms = Arc::clone(prompts.forms());
        let vm = PersistentLiveLua::start(
            table,
            session,
            WritePolicy::CodePatch,
            Duration::from_secs(5),
            Some(Arc::new(bridge)),
        )
        .unwrap();
        Self { child, vm, forms }
    }

    /// Wait until the first form satisfies `check`.
    fn wait(&self, what: &str, check: impl Fn(&[Control]) -> bool) -> Arc<Vec<Control>> {
        let limit = Instant::now() + Duration::from_secs(3);
        loop {
            let forms = self.forms.forms();
            if check(&forms) {
                return forms;
            }
            assert!(Instant::now() < limit, "{what}: {forms:#?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn find(controls: &[Control], kind: ControlKind) -> &Control {
    fn search(controls: &[Control], kind: ControlKind) -> Option<&Control> {
        controls.iter().find_map(|c| {
            (c.kind == kind)
                .then_some(c)
                .or_else(|| search(&c.children, kind))
        })
    }
    search(controls, kind).unwrap_or_else(|| panic!("no {kind:?} in {controls:#?}"))
}

#[test]
fn windows_show_react_and_close() {
    let desktop = Desktop::start(
        r#"
local f = createForm(false)
f.Caption, f.Width, f.Height = 'Presets', 720, 240
f.Position = poScreenCenter
f.BorderStyle = bsSingle
f.Color = 0x0000FF
f.Font.Color = 0xFFFFFF
local title = createLabel(f)
title.Caption = 'Hello'
title.Font.Size = 14
title.Font.Style = '[fsBold]'
assert(title.Width > 0 and title.Height >= 14)
local box = createPanel(f)
box.Align = alBottom
box.Height = 100
assert(box.Width == 720 and box.Top == 140)
local edit = createEdit(box)
local memo = createMemo(box)
memo.Lines.add('one')
local seen = {}
edit.OnChange = function(sender) memo.Lines.add(sender.Text) end
local button = createButton(box)
button.Caption = 'Count'
local n = 0
button.OnClick = function(sender) n = n + 1 sender.Caption = 'Count '..n end
button.OnMouseEnter = function(sender) sender.Color = 0x00FF00 end
f.OnResize = function() title.Caption = f.Width..'x'..f.Height end
f.OnClose = function() if n < 2 then return caNone end return caHide end
f.show()
"#,
    );
    let shown = desktop.wait("shown", |f| f.len() == 1);
    let form = &shown[0];
    assert_eq!(form.text, "Presets");
    assert_eq!(form.rect[2..], [720., 240.]);
    assert_eq!(form.color, Some(0xFF0000), "Delphi stores blue first");
    assert!(!form.resizable && form.placed.is_none());
    let title = find(&shown, ControlKind::Label);
    assert_eq!((title.text.as_str(), title.bold), ("Hello", true));
    assert_eq!(title.font_color, Some(0xFFFFFF), "inherited from the form");
    assert_eq!(
        find(&shown, ControlKind::Panel).rect,
        [0., 140., 720., 100.]
    );
    let button = find(&shown, ControlKind::Button);
    assert!(button.clickable && button.hover && button.enabled);

    desktop.forms.post(button.id, FormAction::Enter);
    desktop.wait("hover", |f| {
        find(f, ControlKind::Button).color == Some(0x00FF00)
    });
    let edit = find(&shown, ControlKind::Edit).id;
    desktop.forms.post(edit, FormAction::Text("two".into()));
    desktop.wait("typing", |f| {
        find(f, ControlKind::Memo).text.replace('\r', "").trim() == "one\ntwo"
    });

    desktop.forms.post(form.id, FormAction::Close);
    desktop.forms.post(button.id, FormAction::Click);
    let clicked = desktop.wait("clicked", |f| {
        f.len() == 1 && find(f, ControlKind::Button).text == "Count 1"
    });
    desktop.forms.post(form.id, FormAction::Resize(800., 300.));
    let resized = desktop.wait("resized", |f| find(f, ControlKind::Label).text == "800x300");
    assert_eq!(resized[0].size_revision, clicked[0].size_revision);
    assert_eq!(
        find(&resized, ControlKind::Panel).rect,
        [0., 200., 800., 100.]
    );
    desktop.forms.post(button.id, FormAction::Click);
    desktop.forms.post(form.id, FormAction::Close);
    desktop.wait("closed", |f| f.is_empty());
}

#[test]
fn a_busy_script_updates_its_window_and_can_be_cancelled() {
    let desktop = Desktop::start(
        r#"
local f = createForm(true)
local bar = createProgressBar(f)
local cancelled = false
local stop = createButton(f)
stop.OnClick = function() cancelled = true end
local go = createCheckBox(f)
go.OnChange = function()
  for i = 1, 100000 do
    bar.Position = i % 100
    processMessages()
    if cancelled then f.Caption = 'Cancelled' return end
    sleep(1)
  end
end
"#,
    );
    let shown = desktop.wait("shown", |f| f.len() == 1);
    let id = |kind| find(&shown, kind).id;
    desktop
        .forms
        .post(id(ControlKind::CheckBox), FormAction::Check(true));
    desktop.wait("progress", |f| {
        find(f, ControlKind::ProgressBar).position > 5.
    });
    desktop
        .forms
        .post(id(ControlKind::Button), FormAction::Click);
    let done = desktop.wait("cancelled", |f| f[0].text == "Cancelled");
    assert!(find(&done, ControlKind::CheckBox).checked);
}

#[test]
fn failing_callbacks_are_reported_and_windows_end_with_the_vm() {
    let desktop = Desktop::start(
        r#"
local f = createForm(true)
local b = createButton(f)
local n = 0
b.OnClick = function() n = n + 1 if n == 1 then error('broken button') end b.Caption = 'ok' end
"#,
    );
    let shown = desktop.wait("shown", |f| f.len() == 1);
    let button = find(&shown, ControlKind::Button).id;
    desktop.forms.post(button, FormAction::Click);
    let limit = Instant::now() + Duration::from_secs(3);
    let errors = loop {
        let reports = desktop.vm.take_auto_timer_reports();
        if let Some(report) = reports.into_iter().find(|r| !r.errors.is_empty()) {
            break report.errors.join("\n");
        }
        assert!(Instant::now() < limit, "no error reported");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(errors.contains("broken button"), "{errors}");
    desktop.forms.post(button, FormAction::Click);
    desktop.wait("still usable", |f| {
        find(f, ControlKind::Button).text == "ok"
    });
    desktop.vm.shutdown();
    desktop.wait("gone", |f| f.is_empty());
}

#[test]
fn a_faulty_script_cannot_flood_the_desktop_with_windows() {
    let desktop = Desktop::start("for i = 1, 40 do createForm(true) end");
    let shown = desktop.wait("shown", |f| !f.is_empty());
    assert_eq!(shown.len(), 32);
}

#[test]
fn autonomous_timer_and_faulty_destroy_keep_windows_consistent() {
    let desktop = Desktop::start(
        r#"
local f = createForm(false)
f.Caption = 'from timer'
local t = createTrackBar(f)
t.Position = ''
local timer = createTimer(nil)
timer.Interval = 15
timer.OnTimer = function(self)
  self.Enabled = false
  f.show()
end
local doomed = createForm(true)
doomed.Caption = 'doomed'
doomed.OnDestroy = function() error('boom on destroy') end
local btn = createButton(doomed)
btn.OnClick = function() doomed.destroy() end
"#,
    );
    desktop
        .vm
        .enable_auto_timers(Duration::from_millis(15), || {})
        .unwrap();
    let shown = desktop.wait("timer showed form", |f| {
        f.iter().any(|w| w.text == "from timer") && f.iter().any(|w| w.text == "doomed")
    });
    let doomed = shown.iter().find(|w| w.text == "doomed").unwrap();
    let btn = find(std::slice::from_ref(doomed), ControlKind::Button).id;
    desktop.forms.post(btn, FormAction::Click);
    // Even though OnDestroy raised, the destroyed form must disappear.
    desktop.wait("doomed removed", |f| {
        f.len() == 1 && f[0].text == "from timer"
    });
}
