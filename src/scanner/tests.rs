use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::atomic::AtomicI32,
};

#[test]
fn project_preset_restores_controls_without_private_session_data() {
    let mut scanner = Scanner::default();
    scanner.load_preset(
        Preset {
            kind: Kind::I32,
            between: true,
            unaligned: true,
            limit_mib: 124,
        },
        "private-process",
    );
    scanner.value = "private-low".into();
    scanner.high = "private-high".into();
    let preset = scanner.preset();
    assert!(!serde_json::to_string(&preset).unwrap().contains("private"));
    scanner.load_preset(preset, "game");
    scanner.select(None);
    assert!(scanner.preset() == preset);
    assert_eq!(scanner.search, "game");
    assert!(scanner.value.is_empty() && scanner.high.is_empty());
    assert!(scanner.selected.is_none() && scanner.session.is_none());
    scanner.load_preset(
        Preset {
            kind: Kind::Utf8,
            limit_mib: 9999,
            ..preset
        },
        "",
    );
    assert!(scanner.mode == Mode::Exact && !scanner.unaligned);
    assert_eq!(scanner.limit_mib, Some(4096));
}

fn render(scanner: &mut Scanner, ctx: &egui::Context) {
    ctx.run_ui(Default::default(), |ui| {
        scanner.poll(ui);
        let mut panes = crate::desktop::workspace::Workspace::default().panes(ui, true, false);
        scanner.draw(panes.scan.as_mut().unwrap())
    })
    .textures_delta
    .clear();
}

fn finish(scanner: &mut Scanner, ctx: &egui::Context) {
    let start = Instant::now();
    while scanner.job.is_some() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "Worker did not finish"
        );
        render(scanner, ctx);
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn shift_range_preserves_other_checks_and_rejects_oversized_batches() {
    let mut selection = Selection::default();
    selection.toggle(2, true, false);
    selection.toggle(9, true, false);
    selection.toggle(5, true, true);
    assert_eq!(selection.rows, BTreeSet::from([2, 5, 6, 7, 8, 9]));
    selection.toggle(8, false, true);
    assert_eq!(selection.rows, BTreeSet::from([2, 9]));
    selection.toggle(20, true, false);
    selection.toggle(20 + watch::LIMIT - 3, true, true);
    assert_eq!(selection.rows.len(), watch::LIMIT);
    selection.toggle(200_000, true, true);
    assert!(selection.overflow && !selection.rows.contains(&200_000));
    selection.toggle(10, true, false);
    assert!(selection.overflow && !selection.rows.contains(&10));
    selection.toggle(9, false, false);
    assert!(!selection.overflow && !selection.rows.contains(&9));
}

#[test]
fn keyboard_chooses_one_process_then_selects_the_value_without_scanning() {
    use crate::desktop::tests::{click, frame, shortcut};
    use egui::{Event, Key, Modifiers};
    let ctx = egui::Context::default();
    crate::desktop::style(&ctx);
    let mut app = crate::desktop::App::default();
    frame(&ctx, &mut app, vec![]);
    let mut child = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
    click(&ctx, &mut app, "Select a game");
    frame(&ctx, &mut app, vec![]);
    let pid = child.id();
    app.scanner.games.retain(|p| p.pid == pid);
    assert!(!app.scanner.games.is_empty());
    app.scanner.games.push(app.scanner.games[0].clone());
    frame(&ctx, &mut app, vec![Event::Text(pid.to_string())]);
    shortcut(&ctx, &mut app, Key::Enter, Modifiers::NONE);
    assert!(app.scanner.selected.is_none());
    app.scanner.games.pop();
    shortcut(&ctx, &mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(app.scanner.selected.as_ref().unwrap().pid, pid);
    assert!(
        app.scanner
            .session
            .as_ref()
            .is_some_and(|s| s.process().pid == pid && !s.is_writable())
    );
    frame(&ctx, &mut app, vec![Event::Text("1234".into())]);
    assert_eq!(app.scanner.value, "1234");
    app.scanner.hidden = true;
    app.scanner.unknown = true;
    shortcut(&ctx, &mut app, Key::L, Modifiers::COMMAND);
    frame(&ctx, &mut app, vec![Event::Text("567".into())]);
    assert_eq!(app.scanner.value, "567");
    assert!(!app.scanner.hidden && !app.scanner.unknown);
    assert!(app.scanner.job.is_none());
    app.scanner.select(None);
    assert!(child.wait().unwrap().success());
}

#[test]
fn interval_controls_and_history_restore_the_completed_scan() {
    use crate::desktop::tests::{click, frame, label};
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "desktop::scanner::tests::worker_cancel_and_failed_scan_keep_results",
            "--nocapture",
        ])
        .env("CHEAT_STAR_WORKER_FIXTURE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let address = lines
        .by_ref()
        .map(Result::unwrap)
        .find_map(|s| s.strip_prefix("ready ").and_then(|v| v.parse::<u64>().ok()))
        .unwrap();
    let ctx = egui::Context::default();
    crate::desktop::style(&ctx);
    let mut app = crate::desktop::App::default();
    app.scanner.select(
        Process::list()
            .unwrap()
            .into_iter()
            .find(|p| p.pid == child.id()),
    );
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Exact");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Between");
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Minimum").is_some() && label(&out, "Maximum").is_some());
    click(&ctx, &mut app, "Unaligned");
    app.scanner.value = "552310084".into();
    app.scanner.high = "552310086".into();
    click(&ctx, &mut app, "First scan");
    finish(&mut app.scanner, &ctx);
    let first = app.scanner.results.as_ref().unwrap().snapshot.clone();
    assert!(first.unaligned() && first.hits().iter().any(|h| h.address == address));
    click(&ctx, &mut app, "All");
    assert_eq!(app.scanner.selection.rows.len(), first.count());
    let full = crate::desktop::EXAMPLE.replace("<ID>10", "<ID>4294967295");
    app.doc = Some(crate::desktop::Editor::new(
        cheat_star::Table::parse(full.clone()).unwrap(),
        None,
    ));
    click(&ctx, &mut app, &format!("Add selected ({})", first.count()));
    assert!(app.error.is_some());
    assert_eq!(app.scanner.selection.rows.len(), first.count());
    assert_eq!(app.doc.take().unwrap().table.to_xml().unwrap(), full);
    app.error = None;
    click(&ctx, &mut app, "Clear");
    assert!(app.scanner.selection.rows.is_empty());
    click(&ctx, &mut app, "Unaligned");
    assert!(!app.scanner.can_refine());
    click(&ctx, &mut app, "Unaligned");
    assert!(app.scanner.can_refine());
    app.scanner.value = "552310085".into();
    app.scanner.high = "552310085".into();
    click(&ctx, &mut app, "Next scan");
    finish(&mut app.scanner, &ctx);
    assert_eq!(app.scanner.history.len(), 1);
    let second = app.scanner.results.as_ref().unwrap().snapshot.clone();
    assert!(second.hits().iter().any(|h| h.address == address));
    app.scanner.high = "1".into();
    assert!(app.scanner.start(false).is_err());
    assert_eq!(app.scanner.history.len(), 1);
    assert!(Arc::ptr_eq(
        &second,
        &app.scanner.results.as_ref().unwrap().snapshot
    ));
    app.scanner.mode = Mode::Exact;
    app.scanner.unaligned = false;
    app.scanner.start(true).unwrap();
    finish(&mut app.scanner, &ctx);
    assert_eq!(app.scanner.history.len(), 2);
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "History (2)");
    frame(&ctx, &mut app, vec![]);
    let item = format!(
        "{} · {} matches · unaligned\n{}",
        first.kind().name(),
        first.count(),
        app.scanner.history[1].label()
    );
    click(&ctx, &mut app, &item);
    assert!(app.scanner.history.is_empty());
    assert!(app.scanner.unaligned && app.scanner.mode == Mode::Between);
    assert_eq!(app.scanner.value, "552310084");
    assert_eq!(app.scanner.high, "552310086");
    assert!(Arc::ptr_eq(
        &first,
        &app.scanner.results.as_ref().unwrap().snapshot
    ));
    app.scanner.mode = Mode::Unchanged;
    for _ in 0..13 {
        app.scanner.start(false).unwrap();
        finish(&mut app.scanner, &ctx);
    }
    assert_eq!(app.scanner.history.len(), 12);
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Undo");
    assert_eq!(app.scanner.history.len(), 11);
    click(&ctx, &mut app, "History (11)");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Clear history");
    assert!(app.scanner.history.is_empty() && app.scanner.results.is_some());
    app.scanner.select(None);
    writeln!(child.stdin.take().unwrap(), "done").unwrap();
    assert!(child.wait().unwrap().success());
}

#[test]
fn worker_cancel_and_failed_scan_keep_results() {
    if std::env::var_os("CHEAT_STAR_WORKER_FIXTURE").is_some() {
        let buffer = std::array::from_fn::<_, 64, _>(|i| {
            AtomicI32::new(if i == 16 { 552_310_085 } else { i as i32 })
        });
        let score = &buffer[16];
        let slot = std::sync::atomic::AtomicUsize::new(score.as_ptr() as usize);
        println!("\nready {}", score.as_ptr() as usize);
        println!("{:X}", slot.as_ptr() as usize);
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        std::hint::black_box((&buffer, &slot));
        return;
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "desktop::scanner::tests::worker_cancel_and_failed_scan_keep_results",
            "--nocapture",
        ])
        .env("CHEAT_STAR_WORKER_FIXTURE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let address = lines
        .by_ref()
        .map(Result::unwrap)
        .find_map(|s| s.strip_prefix("ready ").and_then(|v| v.parse::<u64>().ok()))
        .unwrap();
    let slot = lines.next().unwrap().unwrap();
    let ctx = egui::Context::default();
    crate::desktop::style(&ctx);
    let mut app = crate::desktop::App::default();
    crate::desktop::tests::frame(&ctx, &mut app, vec![]);
    crate::desktop::tests::click(&ctx, &mut app, "Select a game");
    crate::desktop::tests::frame(&ctx, &mut app, vec![]);
    crate::desktop::tests::frame(
        &ctx,
        &mut app,
        vec![egui::Event::Text(child.id().to_string())],
    );
    let game = app
        .scanner
        .games
        .iter()
        .find(|p| p.pid == child.id())
        .unwrap();
    let label = format!("{}  ·  {}", game.name, game.pid);
    crate::desktop::tests::click(&ctx, &mut app, &label);
    assert_eq!(app.scanner.selected.as_ref().unwrap().pid, child.id());
    let mut scanner = app.scanner;
    scanner.value = "552310085".into();
    scanner.start(true).unwrap();
    finish(&mut scanner, &ctx);
    let hit = scanner.results.as_ref().unwrap().snapshot.clone();
    assert!(hit.hits().iter().any(|h| h.address == address));
    scanner.mode = Mode::Unchanged;
    scanner.start(false).unwrap();
    scanner.job.as_ref().unwrap().progress.cancel();
    finish(&mut scanner, &ctx);
    assert!(Arc::ptr_eq(
        &hit,
        &scanner.results.as_ref().unwrap().snapshot
    ));
    scanner.value = "bad".into();
    assert!(scanner.start(true).is_err());
    assert!(Arc::ptr_eq(
        &hit,
        &scanner.results.as_ref().unwrap().snapshot
    ));
    scanner.start(false).unwrap();
    finish(&mut scanner, &ctx);
    assert!(Arc::ptr_eq(
        &hit,
        &scanner.history.front().unwrap().snapshot
    ));
    scanner.unknown = true;
    let start = Instant::now();
    while scanner.estimate.is_none() {
        assert!(start.elapsed() < Duration::from_secs(5));
        render(&mut scanner, &ctx);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(matches!(scanner.estimate, Some(Ok(_))));
    scanner.start(true).unwrap();
    finish(&mut scanner, &ctx);
    assert!(!scanner.unknown && scanner.mode == Mode::Changed);
    scanner.mode = Mode::Exact;
    scanner.value = "552310085".into();
    scanner.start(false).unwrap();
    finish(&mut scanner, &ctx);
    assert!(
        scanner
            .results
            .as_ref()
            .unwrap()
            .snapshot
            .hits()
            .iter()
            .any(|h| h.address == address)
    );
    let row = scanner
        .results
        .as_ref()
        .unwrap()
        .snapshot
        .hits()
        .iter()
        .position(|h| h.address == address)
        .unwrap();
    scanner.selection.rows.insert(row);

    let mut app = crate::desktop::App {
        scanner,
        ..Default::default()
    };
    crate::desktop::style(&ctx);
    crate::desktop::tests::frame(&ctx, &mut app, vec![]);
    crate::desktop::tests::click(&ctx, &mut app, "Add selected (1)");
    crate::desktop::tests::frame(&ctx, &mut app, vec![]);
    wait_sample(&ctx, &mut app);
    let doc = app.doc.as_ref().unwrap();
    assert_eq!(
        doc.table.entries[0].direct_address().unwrap().location,
        address
    );
    assert_eq!(doc.watches.value(0), Some("552310085"));
    assert!(!doc.table.to_xml().unwrap().contains("<Value>"));
    let hex = format!("{address:X}");
    crate::desktop::tests::click(&ctx, &mut app, &hex);
    crate::desktop::tests::click(&ctx, &mut app, &hex);
    assert!(!app.scanner.hidden);
    let doc = app.doc.as_ref().unwrap();
    assert_eq!(doc.table.entries.len(), 2);
    assert_eq!(
        doc.table.entries[1].direct_address().unwrap().location,
        address
    );
    check_memory_viewer(&ctx, &mut app, address);
    let doc = app.doc.as_mut().unwrap();
    doc.selected = Some(0);
    doc.organization.extra.insert(1);
    doc.execute_command(crate::desktop::organize::Command::Arrange(
        cheat_star::Arrange::Group,
    ))
    .unwrap();
    assert!(!doc.watches.contains(0));
    assert_eq!(doc.watches.value(1), Some("552310085"));
    doc.execute_command(crate::desktop::organize::Command::Undo)
        .unwrap();
    assert_eq!(doc.watches.value(0), Some("552310085"));
    assert!(!doc.watches.contains(3));
    check_bound_symbol(&ctx, &mut app, slot, address);
    // Sampling a changed fixture value must not mutate the refinement baseline.
    let snap = app.scanner.results.as_ref().unwrap().snapshot.clone();
    let mut visible = super::visible::VisibleValues::default();
    let session = app.scanner.session.as_ref().unwrap();
    let mut sample = |want: &str| {
        visible.invalidate();
        for _ in 0..200 {
            visible.sample(&ctx, Some(session), &snap, row..row + 1);
            if visible.value(row) == want {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("wanted {want}, got {}", visible.value(row));
    };
    sample("552310085");
    session
        .process()
        .attach_writable()
        .unwrap()
        .write_value(address, Kind::I32, "1234")
        .unwrap();
    sample("1234");
    assert_eq!(snap.display(row).1, "552310085");
    app.scanner.select(None);
    let out = crate::desktop::tests::frame(&ctx, &mut app, vec![]);
    assert!(crate::desktop::tests::label(&out, "Memory viewer").is_none());
    assert!(app.doc.as_ref().unwrap().watches.value(0).is_none());
    let scanner = app.scanner;

    assert!(scanner.history.is_empty() && scanner.results.is_none());
    writeln!(child.stdin.take().unwrap(), "done").unwrap();
    assert!(child.wait().unwrap().success());
}

fn check_memory_viewer(ctx: &egui::Context, app: &mut crate::desktop::App, address: u64) {
    use crate::desktop::tests::{click, click_with, frame, label};
    click_with(
        ctx,
        app,
        &format!("{address:X}"),
        egui::PointerButton::Secondary,
    );
    frame(ctx, app, vec![]);
    click(ctx, app, "Browse memory");
    wait_page(ctx, app);
    frame(ctx, app, vec![]);
    let out = frame(ctx, app, vec![]);
    for text in [
        "Memory viewer",
        "ASCII",
        "Next page",
        "Auto · 1 s",
        "Add to table",
    ] {
        assert!(label(&out, text).is_some(), "missing {text}");
    }
    click(ctx, app, "95");
    let out = frame(ctx, app, vec![]);
    assert!(label(&out, &format!("{:016X}", address + 1)).is_some());
    click(ctx, app, "E");
    let out = frame(ctx, app, vec![]);
    assert!(label(&out, &format!("{address:016X}")).is_some());
    click(ctx, app, "Next page");
    wait_page(ctx, app);
    let out = frame(ctx, app, vec![]);
    let next = address + crate::desktop::memory::DEFAULT_PAGE as u64;
    assert!(label(&out, &format!("{next:016X}")).is_some());
    click(ctx, app, "Previous page");
    wait_page(ctx, app);
    click(ctx, app, "Add to table");
    let doc = app.doc.as_ref().unwrap();
    assert_eq!(doc.table.entries.len(), 3);
    assert_eq!(
        doc.table.entries[2].direct_address().unwrap().location,
        address
    );
    assert!(!doc.table.to_xml().unwrap().contains("552310085"));
}

fn check_bound_symbol(
    ctx: &egui::Context,
    app: &mut crate::desktop::App,
    slot: String,
    address: u64,
) {
    use crate::desktop::tests::{click, frame};
    let source = "<CheatTable><CheatEntries><CheatEntry><VariableType>4 Bytes</VariableType><Address>[scoreSlot]</Address></CheatEntry></CheatEntries></CheatTable>";
    let table = cheat_star::Table::parse(source.into()).unwrap();
    app.doc = Some(crate::desktop::Editor::new(table, None));
    app.scanner.hidden = true;
    frame(ctx, app, vec![]);
    click(ctx, app, "Watch value");
    wait_sample(ctx, app);
    assert_eq!(
        app.doc.as_ref().unwrap().watches.status_text(0),
        Some("Unavailable")
    );
    click(ctx, app, "Compatibility");
    frame(ctx, app, vec![]);
    click(ctx, app, "Symbols (1)");
    frame(ctx, app, vec![]);
    click(ctx, app, "scoreslot");
    frame(ctx, app, vec![]);
    click(ctx, app, "Hex base address");
    frame(ctx, app, vec![egui::Event::Text(slot.clone())]);
    click(ctx, app, "Bind");
    wait_sample(ctx, app);
    let doc = app.doc.as_ref().unwrap();
    let result = doc.watches.reading(0).unwrap();
    assert_eq!(result.location, address);
    assert_eq!(result.value, "552310085");
    assert_eq!(doc.table.to_xml().unwrap(), source);
    click(ctx, app, "Unbind");
    wait_sample(ctx, app);
    click(ctx, app, "Close");
    frame(ctx, app, vec![]);
    assert_eq!(
        app.doc.as_ref().unwrap().watches.status_text(0),
        Some("Unavailable")
    );
    click(ctx, app, "Hex base address");
    frame(ctx, app, vec![egui::Event::Text(slot)]);
    click(ctx, app, "Bind");
    wait_sample(ctx, app);
    click(ctx, app, "Browse memory");
    wait_page(ctx, app);
    frame(ctx, app, vec![]);
    let out = frame(ctx, app, vec![]);
    assert!(crate::desktop::tests::label(&out, "Memory viewer").is_some());
    assert!(crate::desktop::tests::label(&out, &format!("{address:016X}")).is_some());
}

fn wait_sample(ctx: &egui::Context, app: &mut crate::desktop::App) {
    for _ in 0..200 {
        crate::desktop::tests::frame(ctx, app, vec![]);
        if app.doc.as_ref().unwrap().watches.status_text(0) != Some("…") {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("watch sample timeout")
}
fn wait_page(ctx: &egui::Context, app: &mut crate::desktop::App) {
    for _ in 0..200 {
        let out = crate::desktop::tests::frame(ctx, app, vec![]);
        if crate::desktop::tests::label(&out, "Add to table").is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("memory page timeout")
}

#[test]
fn mode_switch_marks_scanner_busy_and_blocks_scan_start() {
    let mut child = cheat_star::scan::Launched::command("cat", &[]).unwrap();
    let process = child.process().clone();
    let rw_session = Arc::new(child.attach_writable().unwrap());

    let ctx = egui::Context::default();
    crate::desktop::style(&ctx);
    let mut scanner = Scanner::default();
    scanner.select(Some(process.clone()));
    scanner.session = Some(rw_session);
    scanner.value = "123".into();

    assert!(!scanner.busy());
    assert!(scanner.session.as_ref().unwrap().is_writable());

    // Begin a pending return to Read-Only without polling it to completion yet.
    scanner.switching = Some((process.clone(), AccessMode::ReadOnly));
    assert!(scanner.busy());

    // Direct start() must fail and must NOT cancel the pending switch.
    assert!(scanner.start(true).is_err());
    assert!(scanner.job.is_none());
    assert_eq!(
        scanner.switching,
        Some((process.clone(), AccessMode::ReadOnly))
    );

    // F5 keyboard shortcut while switching must also be ignored without cancelling switching.
    let f5 = egui::RawInput {
        events: vec![egui::Event::Key {
            key: egui::Key::F5,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    };
    ctx.run_ui(f5, |ui| {
        scanner.shortcuts(ui.ctx());
    })
    .textures_delta
    .clear();
    assert!(scanner.job.is_none());
    assert_eq!(
        scanner.switching,
        Some((process.clone(), AccessMode::ReadOnly))
    );
    assert!(scanner.busy());

    // Polling completes the pending return to Read-Only.
    let deadline = Instant::now() + Duration::from_secs(5);
    while scanner.switching.is_some() {
        assert!(Instant::now() < deadline, "mode switch did not complete");
        render(&mut scanner, &ctx);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!scanner.busy());
    assert!(!scanner.session.as_ref().unwrap().is_writable());

    scanner.select(None);
    child.stop().unwrap();
}
