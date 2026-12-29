use super::*;
use egui::{Event, FullOutput, Pos2, RawInput, Rect, Shape};

pub(crate) fn frame(ctx: &Context, app: &mut App, events: Vec<Event>) -> FullOutput {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(760., 480.))),
        // Three frames per click. Allow separate clicks before a double-click.
        predicted_dt: 0.09,
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    output
}

pub(crate) fn label(output: &FullOutput, text: &str) -> Option<Pos2> {
    output.shapes.iter().find_map(|s| match &s.shape {
        Shape::Text(t) if t.galley.text() == text => {
            let center = t.pos + t.galley.size() * 0.5;
            assert!(s.clip_rect.contains(center), "clipped text: {text}");
            Some(center)
        }
        _ => None,
    })
}

/// The box in front of a table row, if it has the expected state.
pub(crate) fn checkbox(output: &FullOutput, row: &str, on: bool) -> Option<Pos2> {
    let y = output.shapes.iter().find_map(|s| match &s.shape {
        Shape::Text(t) if t.galley.text().trim_start_matches("• ") == row && t.pos.x < 400. => {
            Some(t.pos.y + t.galley.size().y * 0.5)
        }
        _ => None,
    })?;
    output.shapes.iter().find_map(|s| match &s.shape {
        Shape::Rect(r)
            if r.rect.size() == egui::Vec2::splat(rows::BOX)
                && (r.rect.center().y - y).abs() < 2.
                && (r.fill != INK) == on =>
        {
            Some(r.rect.center())
        }
        _ => None,
    })
}

pub(crate) fn click(ctx: &Context, app: &mut App, text: &str) {
    click_with(ctx, app, text, egui::PointerButton::Primary);
}

pub(crate) fn click_with(ctx: &Context, app: &mut App, text: &str, button: egui::PointerButton) {
    modified_click(ctx, app, text, button, Modifiers::NONE);
}

pub(crate) fn click_primary(ctx: &Context, app: &mut App, pos: Pos2) {
    click_at(ctx, app, pos, egui::PointerButton::Primary, Modifiers::NONE);
}

fn modified_click(
    ctx: &Context,
    app: &mut App,
    text: &str,
    button: egui::PointerButton,
    modifiers: Modifiers,
) {
    let mut output = frame(ctx, app, vec![]);
    // The home preview and its dialogs can contain the same project or checkbox.
    if app.library.is_some()
        || (app.home.is_some() && (app.settings.open || app.project_dialog.is_some()))
    {
        output.shapes.reverse();
    }
    let pos = label(&output, text).unwrap_or_else(|| panic!("missing {text}"));
    click_at(ctx, app, pos, button, modifiers);
}

fn click_at(
    ctx: &Context,
    app: &mut App,
    pos: Pos2,
    button: egui::PointerButton,
    modifiers: Modifiers,
) {
    for pressed in [true, false] {
        frame(
            ctx,
            app,
            vec![
                Event::ModifiersChanged(modifiers),
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers,
                },
            ],
        );
    }
    if modifiers != Modifiers::NONE {
        frame(ctx, app, vec![Event::ModifiersChanged(Modifiers::NONE)]);
    }
}

pub(crate) fn shortcut(ctx: &Context, app: &mut App, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        frame(
            ctx,
            app,
            vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }],
        );
    }
}

#[test]
fn report_filters_symbols_and_reveals_nested_rows() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Explore the example");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Collapse all");
    click(&ctx, &mut app, "Compatibility");
    frame(&ctx, &mut app, vec![]);
    let out = frame(&ctx, &mut app, vec![]);
    for s in [
        "CT compatibility",
        "Standalone 1",
        "External 2",
        "Groups 2",
        "Table Lua inactive",
    ] {
        assert!(label(&out, s).is_some(), "{s}");
    }
    click(&ctx, &mut app, "Standalone 1");
    frame(&ctx, &mut app, vec![]);
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "#21  Time of day").is_some());
    assert!(label(&out, "#11  Energy").is_none());
    click(&ctx, &mut app, "Symbols (1)");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "demo");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "#12  Movement speed");
    let doc = app.doc.as_ref().unwrap();
    assert_eq!(doc.selected, Some(2));
    assert!(!doc.collapsed[0] && doc.report.is_none());
    assert_eq!(doc.table.to_xml().unwrap(), EXAMPLE);
    app.doc.as_mut().unwrap().table.entries[2].address.value = "[".into();
    shortcut(&ctx, &mut app, Key::I, Modifiers::COMMAND);
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Unsupported 1").is_some());
    shortcut(&ctx, &mut app, Key::D, Modifiers::COMMAND);
    shortcut(&ctx, &mut app, Key::Escape, Modifiers::NONE);
    let doc = app.doc.as_ref().unwrap();
    assert!(doc.report.is_none());
    assert_eq!(doc.table.entries.len(), 5);
}

#[test]
fn change_type_from_inspector_and_undo_revert() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Explore the example");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Energy");
    click(&ctx, &mut app, "Edit type & pointer");
    frame(&ctx, &mut app, vec![]);
    // The inspector behind the modal also shows the current type.
    let mut top = frame(&ctx, &mut app, vec![]);
    top.shapes.reverse();
    click_at(
        &ctx,
        &mut app,
        label(&top, Kind::U32.name()).unwrap(),
        egui::PointerButton::Primary,
        Modifiers::NONE,
    );
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, Kind::Utf16.name());
    frame(&ctx, &mut app, vec![]);
    assert!(label(&frame(&ctx, &mut app, vec![]), "code units").is_some());
    click(&ctx, &mut app, "Apply");
    let plan = app.doc.as_ref().unwrap().table.watch(1).unwrap();
    assert_eq!((plan.kind, plan.bytes), (Kind::Utf16, 32));
    click(&ctx, &mut app, "Revert entry");
    assert!(!app.doc.as_ref().unwrap().table.changed());
    shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(app.doc.as_ref().unwrap().table.watch(1).unwrap(), plan);
    shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    assert!(!app.doc.as_ref().unwrap().table.changed());
}

#[test]
fn edit_a_duplicate_at_minimum_window_size() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Explore the example");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Movement speed");
    shortcut(&ctx, &mut app, Key::D, Modifiers::COMMAND);
    assert_eq!(app.doc.as_ref().unwrap().selected, Some(3));
    shortcut(&ctx, &mut app, Key::E, Modifiers::COMMAND);
    assert!(app.doc.as_ref().unwrap().dialog.is_some());
    shortcut(&ctx, &mut app, Key::D, Modifiers::COMMAND);
    click(&ctx, &mut app, "Down");
    click(&ctx, &mut app, "Add offset");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Apply");
    let doc = app.doc.as_ref().unwrap();
    assert!(doc.dialog.is_none());
    assert_eq!(doc.table.entries.len(), 6);
    assert_eq!(doc.table.entries[3].offsets, ["0", "8", "20"]);
    assert_eq!(doc.table.entries[2].offsets, ["20", "8"]);
    shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(
        app.doc.as_ref().unwrap().table.entries[3].offsets,
        ["20", "8"]
    );
    shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    let doc = app.doc.as_ref().unwrap();
    assert_eq!(doc.selected, Some(2));
    assert_eq!(doc.table.to_xml().unwrap(), EXAMPLE);
    click(&ctx, &mut app, "Edit type & pointer");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Remove");
    shortcut(&ctx, &mut app, Key::Escape, Modifiers::NONE);
    let doc = app.doc.as_ref().unwrap();
    assert!(doc.dialog.is_none());
    assert!(!doc.table.changed());
}

#[test]
fn select_group_rename_and_undo_from_keyboard() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Explore the example");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Energy");
    modified_click(
        &ctx,
        &mut app,
        "Movement speed",
        egui::PointerButton::Primary,
        Modifiers::COMMAND,
    );
    assert!(label(&frame(&ctx, &mut app, vec![]), "2 selected").is_some());
    shortcut(&ctx, &mut app, Key::G, Modifiers::COMMAND);
    assert_eq!(app.doc.as_ref().unwrap().selected, Some(1));
    frame(&ctx, &mut app, vec![Event::Text("Ski".into())]);
    frame(&ctx, &mut app, vec![Event::Text("lls".into())]);
    let doc = app.doc.as_ref().unwrap();
    assert_eq!(doc.table.entries[1].description.value, "Skills");
    assert_eq!(doc.table.entries[3].parent, Some(1));
    shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(
        app.doc.as_ref().unwrap().table.entries[1].description.value,
        "New group"
    );
    shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    let doc = app.doc.as_ref().unwrap();
    assert_eq!(doc.table.to_xml().unwrap(), EXAMPLE);
    assert_eq!(doc.organization.extra.len(), 1);
    assert!(!doc.table.changed());
}

#[test]
fn undo_added_and_removed_rows_and_empty_group() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "New group");
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.doc.as_ref().unwrap().table.entries[0].kind, "Group");
    click(&ctx, &mut app, "Remove new entry");
    assert!(app.doc.as_ref().unwrap().table.entries.is_empty());
    shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(app.doc.as_ref().unwrap().table.entries.len(), 1);
    shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    assert!(!app.doc.as_ref().unwrap().table.changed());
    app.transfer(vec![Record::direct(
        "Gold".into(),
        cheat_star::Address::parse("CAFE", Kind::I32, 1).unwrap(),
    )]);
    shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    assert!(app.doc.unwrap().table.entries.is_empty());
}

#[test]
fn menu_moves_entry_to_another_group() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Explore the example");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Energy");
    click(&ctx, &mut app, "Organize");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Move to");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "World  ·  #20");
    let doc = app.doc.as_ref().unwrap();
    assert_eq!(doc.selected, Some(4));
    assert_eq!(doc.table.entries[4].parent, Some(2));
    assert_eq!(doc.table.entries[4].description.value, "Energy");
}

#[test]
fn move_from_menu_and_restore_selection() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Explore the example");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Energy");
    click(&ctx, &mut app, "Organize");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Move down");
    frame(&ctx, &mut app, vec![]);
    let doc = app.doc.as_ref().unwrap();
    assert_eq!(doc.selected, Some(2));
    assert_eq!(doc.table.entries[2].description.value, "Energy");
    shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(app.doc.as_ref().unwrap().selected, Some(1));
    shortcut(&ctx, &mut app, Key::ArrowDown, Modifiers::ALT);
    assert_eq!(app.doc.as_ref().unwrap().selected, Some(2));
    shortcut(&ctx, &mut app, Key::ArrowUp, Modifiers::ALT);
    assert_eq!(app.doc.as_ref().unwrap().table.to_xml().unwrap(), EXAMPLE);
    modified_click(
        &ctx,
        &mut app,
        "World",
        egui::PointerButton::Primary,
        Modifiers::SHIFT,
    );
    assert_eq!(app.doc.as_ref().unwrap().organization.extra.len(), 2);
}

#[test]
fn manual_address_can_create_and_remove_first_record() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Add address");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Add to table");
    assert!(app.doc.is_none());
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "e.g. 0x1234ABCD");
    frame(&ctx, &mut app, vec![Event::Text("0xF1234".into())]);
    click(&ctx, &mut app, "Add to table");
    let doc = app.doc.as_ref().unwrap();
    assert_eq!(doc.table.entries[0].address.value, "F1234");
    assert!(doc.table.changed());
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Remove new entry");
    assert!(app.doc.unwrap().table.entries.is_empty());
}

#[test]
fn fixed_types_are_accessible_in_scanner_and_manual_address_picker() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, Kind::I32.name());
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, Kind::Fixed32x1000.name());
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Exact value · e.g. 1.125").is_some());
    click(&ctx, &mut app, "Add address");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "e.g. 0x1234ABCD");
    frame(&ctx, &mut app, vec![Event::Text("1234".into())]);
    click(&ctx, &mut app, Kind::I32.name());
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, Kind::Fixed32x100000.name());
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Add to table");
    let doc = app.doc.as_ref().unwrap();
    assert_eq!(doc.table.watch(0).unwrap().kind, Kind::Fixed32x100000);
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Remove new entry");
    assert!(app.doc.unwrap().table.entries.is_empty());
}

#[test]
fn scanner_does_not_replace_open_document() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Explore the example");
    app.doc.as_mut().unwrap().table.entries[1].description.value = "Keep edits".to_owned();
    frame(&ctx, &mut app, vec![]);
    let out = frame(&ctx, &mut app, vec![]);
    assert!(!app.scanner.hidden);
    for text in ["Value scanner", "First scan", "Next scan", "Process"] {
        assert!(label(&out, text).is_some(), "missing {text}");
    }
    click(&ctx, &mut app, "Unknown initial value");
    assert!(label(&frame(&ctx, &mut app, vec![]), "Limit").is_some());
    click(&ctx, &mut app, "Scanner");
    assert!(app.scanner.hidden);
    assert!(app.doc.unwrap().table.changed());
}

#[test]
fn right_click_targets_the_clicked_entry() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Explore the example");
    frame(&ctx, &mut app, vec![]);
    click_with(&ctx, &mut app, "Energy", egui::PointerButton::Secondary);
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Copy").is_some());
    click(&ctx, &mut app, "Rename");
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![Event::Text("Stamina".into())]);
    assert_eq!(
        app.doc.unwrap().table.entries[1].description.value,
        "Stamina"
    );
}

#[test]
fn rename_selected_entry_with_scanner_open() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Explore the example");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Movement speed");
    frame(
        &ctx,
        &mut app,
        vec![Event::Key {
            key: Key::F2,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    let out = frame(&ctx, &mut app, vec![Event::Text("Speed".into())]);
    let doc = app.doc.as_ref().unwrap();
    assert_eq!(doc.table.entries[2].description.value, "Speed");
    assert_eq!(doc.table.entries[1].description.value, "Energy");
    assert!(label(&out, "Value scanner").is_some());
}

#[test]
fn example_selection_and_folding() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Explore the example");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Movement speed");
    assert_eq!(app.doc.as_ref().unwrap().selected, Some(2));
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Offsets in table order").is_some());
    assert!(label(&out, "Save a copy").is_some());
    click(&ctx, &mut app, "Collapse all");
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Energy").is_none());
    click(&ctx, &mut app, "Expand all");
    assert!(label(&frame(&ctx, &mut app, vec![]), "Energy").is_some());
}

#[test]
fn find_cycles_direct_matches_and_reveals_nested_selection_on_escape() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Explore the example");
    click(&ctx, &mut app, "Collapse all");
    shortcut(&ctx, &mut app, Key::F, Modifiers::COMMAND);
    frame(&ctx, &mut app, vec![Event::Text("DEMO".into())]);
    assert_eq!(app.doc.as_ref().unwrap().selected, Some(1));
    assert!(label(&frame(&ctx, &mut app, vec![]), "1/2").is_some());
    shortcut(&ctx, &mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(app.doc.as_ref().unwrap().selected, Some(2));
    shortcut(&ctx, &mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(app.doc.as_ref().unwrap().selected, Some(1));
    shortcut(&ctx, &mut app, Key::Enter, Modifiers::SHIFT);
    assert_eq!(app.doc.as_ref().unwrap().selected, Some(2));
    click(&ctx, &mut app, "↓");
    assert_eq!(app.doc.as_ref().unwrap().selected, Some(1));
    shortcut(&ctx, &mut app, Key::Escape, Modifiers::NONE);
    let doc = app.doc.as_ref().unwrap();
    assert!(doc.query.is_empty() && !doc.collapsed[0] && doc.collapsed[3]);
    assert_eq!(doc.selected, Some(1));
    shortcut(&ctx, &mut app, Key::F, Modifiers::COMMAND);
    frame(&ctx, &mut app, vec![Event::Text("nothing".into())]);
    assert!(label(&frame(&ctx, &mut app, vec![]), "0/0").is_some());
    shortcut(&ctx, &mut app, Key::Enter, Modifiers::NONE);
    shortcut(&ctx, &mut app, Key::F, Modifiers::COMMAND);
    frame(&ctx, &mut app, vec![Event::Text("Energy".into())]);
    assert_eq!(app.doc.as_ref().unwrap().query, "Energy");
    click(&ctx, &mut app, "×");
    assert_eq!(app.doc.unwrap().table.to_xml().unwrap(), EXAMPLE);
}

#[test]
fn batch_arrives_selected_and_can_be_grouped_and_undone() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Explore the example");
    app.transfer(
        ["1100", "1104", "1108"]
            .into_iter()
            .map(|hex| {
                Record::direct(
                    String::new(),
                    cheat_star::Address::parse(hex, Kind::I32, 1).unwrap(),
                )
            })
            .collect(),
    );
    let doc = app.doc.as_ref().unwrap();
    assert_eq!(doc.selected, Some(5));
    assert_eq!(doc.organization.extra, [6, 7].into_iter().collect());
    shortcut(&ctx, &mut app, Key::G, Modifiers::COMMAND);
    let grouped = app.doc.as_ref().unwrap().table.to_xml().unwrap();
    let table = Table::parse(grouped).unwrap();
    assert!(table.entries[6..9].iter().all(|e| e.parent == Some(5)));
    shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(app.doc.unwrap().table.to_xml().unwrap(), EXAMPLE);
}

#[test]
fn search_selects_a_visible_entry_and_lua_preview_is_bounded() {
    let ctx = Context::default();
    style(&ctx);
    let mut table = Table::parse(EXAMPLE.into()).unwrap();
    table.lua = Some("é".repeat(9000));
    let mut editor = Editor::new(table, None);
    editor.selected = None;
    let mut app = App {
        doc: Some(editor),
        ..Default::default()
    };
    frame(&ctx, &mut app, vec![]);
    frame(
        &ctx,
        &mut app,
        vec![Event::Key {
            key: Key::F,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }],
    );
    frame(&ctx, &mut app, vec![Event::Text("time of day".into())]);
    assert_eq!(app.doc.as_ref().unwrap().selected, Some(4));
    click(&ctx, &mut app, "Table Lua");
    assert!(
        label(
            &frame(&ctx, &mut app, vec![]),
            "Read-only preview • first 8 KiB"
        )
        .is_some()
    );
    assert_eq!(app.doc.unwrap().table.lua.unwrap().len(), 18000);
}

#[test]
fn pending_edits_survive_failed_open_and_close_request() {
    let ctx = Context::default();
    let mut app = App::default();
    let mut table = Table::parse(EXAMPLE.into()).unwrap();
    table.entries[0].description.value = "Changed".into();
    app.doc = Some(Editor::new(table, None));
    app.request(Pending::Open("missing.CT".into()), &ctx);
    assert!(matches!(app.pending, Some(Pending::Open(_))));
    let action = app.pending.take().unwrap();
    app.execute(action, &ctx);
    assert!(app.error.is_some());
    let mut input = RawInput::default();
    input
        .viewports
        .get_mut(&input.viewport_id)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    ctx.run_ui(input, |ui| app.draw(ui)).textures_delta.clear();
    assert!(matches!(app.pending, Some(Pending::Close)));
    assert!(app.doc.unwrap().table.changed());
}

#[test]
#[cfg(target_os = "linux")]
fn writable_toggle_live_edit_and_freeze_in_headless_gui() {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
        sync::atomic::{AtomicI32, Ordering::SeqCst},
        time::Duration,
    };

    if std::env::var_os("CHEAT_STAR_GUI_FREEZE_FIXTURE").is_some() {
        let score = AtomicI32::new(123_456);
        println!("\nready {}", score.as_ptr() as usize);
        let mut out = std::io::stdout().lock();
        for line in std::io::stdin().lock().lines() {
            let line = line.unwrap();
            match line.trim() {
                "READ" => {
                    writeln!(out, "{}", score.load(SeqCst)).unwrap();
                    out.flush().unwrap();
                }
                "QUIT" => {
                    writeln!(out, "OK").unwrap();
                    out.flush().unwrap();
                    break;
                }
                _ => {}
            }
        }
        std::hint::black_box(&score);
        return;
    }

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "desktop::tests::writable_toggle_live_edit_and_freeze_in_headless_gui",
            "--nocapture",
        ])
        .env("CHEAT_STAR_GUI_FREEZE_FIXTURE", "1")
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
    let mut stdin = child.stdin.take().unwrap();
    let mut child_read = || {
        writeln!(stdin, "READ").unwrap();
        stdin.flush().unwrap();
        lines.next().unwrap().unwrap()
    };

    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    let process = cheat_star::scan::Process::by_pid(child.id()).unwrap();
    app.scanner.session = Some(std::sync::Arc::new(process.attach().unwrap()));
    app.transfer(vec![Record::direct(
        "Score".into(),
        cheat_star::Address {
            location: address,
            kind: Kind::I32,
            bytes: 4,
        },
    )]);

    // Wait for initial read-only watch sample.
    for _ in 0..200 {
        frame(&ctx, &mut app, vec![]);
        if app.doc.as_ref().unwrap().watches.value(0) == Some("123456") {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.doc.as_ref().unwrap().watches.value(0), Some("123456"));
    assert!(!app.scanner.session.as_ref().unwrap().is_writable());

    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Read only").is_some());
    assert!(label(&out, "Enable writes").is_some());

    // Explicitly switch to writable mode via Scanner button (async attach).
    click(&ctx, &mut app, "Enable writes");
    for _ in 0..200 {
        frame(&ctx, &mut app, vec![]);
        if app
            .scanner
            .session
            .as_ref()
            .is_some_and(|s| s.is_writable())
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let out = frame(&ctx, &mut app, vec![]);
    assert!(app.scanner.session.as_ref().unwrap().is_writable());
    assert!(label(&out, "Writable").is_some());
    assert!(label(&out, "Switch to read-only").is_some());

    // Give the table & inspector full height in the 760x480 test viewport.
    click(&ctx, &mut app, "Scanner");
    frame(&ctx, &mut app, vec![]);

    // Live write from Inspector input + Write button updates child memory and refreshes watch.
    let key = app.doc.as_ref().unwrap().table.entries[0].key();
    click(&ctx, &mut app, "New value");
    frame(&ctx, &mut app, vec![Event::Text("654321".into())]);
    click(&ctx, &mut app, "Write");
    assert_eq!(child_read(), "654321");
    for _ in 0..200 {
        frame(&ctx, &mut app, vec![]);
        if app.doc.as_ref().unwrap().watches.value(0) == Some("654321") {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.doc.as_ref().unwrap().watches.value(0), Some("654321"));

    // A double-click in the value column edits the value, not the description.
    let out = frame(&ctx, &mut app, vec![]);
    let value_pos = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Text(text) if text.galley.text() == "654321" && text.pos.x < 400. => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .next()
        .unwrap();
    for _ in 0..2 {
        click_at(
            &ctx,
            &mut app,
            value_pos,
            egui::PointerButton::Primary,
            Modifiers::NONE,
        );
    }
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![Event::Text("1001".into())]);
    assert!(label(&frame(&ctx, &mut app, vec![]), "1001").is_some());
    assert_eq!(child_read(), "654321");
    assert_eq!(
        app.doc.as_ref().unwrap().table.entries[0].description.value,
        "Score"
    );
    shortcut(&ctx, &mut app, Key::Escape, Modifiers::NONE);
    frame(&ctx, &mut app, vec![]);
    assert!(app.doc.as_ref().unwrap().batch_edit.is_none());

    // Freeze via Inspector button, verify frozen badge & status bar controls.
    click(&ctx, &mut app, "Freeze");
    let out = frame(&ctx, &mut app, vec![]);
    assert!(app.doc.as_ref().unwrap().watches.is_frozen(key));
    assert_eq!(app.doc.as_ref().unwrap().watches.frozen_count(), 1);
    assert!(label(&out, "1 frozen").is_some());
    assert!(label(&out, "Unfreeze all").is_some());
    assert!(label(&out, "Unfreeze").is_some());
    assert!(checkbox(&out, "Score", true).is_some());

    // Unfreeze via button clears frozen entry.
    click(&ctx, &mut app, "Unfreeze");
    frame(&ctx, &mut app, vec![]);
    assert!(!app.doc.as_ref().unwrap().watches.is_frozen(key));
    assert_eq!(app.doc.as_ref().unwrap().watches.frozen_count(), 0);

    // Re-freeze, then switching back to read-only automatically stops Freezer.
    click(&ctx, &mut app, "Freeze");
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.doc.as_ref().unwrap().watches.frozen_count(), 1);
    click(&ctx, &mut app, "Scanner");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Switch to read-only");
    for _ in 0..200 {
        frame(&ctx, &mut app, vec![]);
        if app
            .scanner
            .session
            .as_ref()
            .is_some_and(|s| !s.is_writable())
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    frame(&ctx, &mut app, vec![]);
    assert!(!app.scanner.session.as_ref().unwrap().is_writable());
    assert_eq!(app.doc.as_ref().unwrap().watches.frozen_count(), 0);
    assert!(app.doc.as_ref().unwrap().watches.contains(0));

    writeln!(stdin, "QUIT").unwrap();
    stdin.flush().unwrap();
    assert_eq!(lines.next().unwrap().unwrap(), "OK");
    assert!(child.wait().unwrap().success());
}

#[test]
#[cfg(target_os = "linux")]
fn hex_and_whole_watches_preserve_semantics_in_gui_edit_and_freeze() {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
        sync::atomic::{AtomicI32, AtomicI64, Ordering::SeqCst},
        time::Duration,
    };

    if std::env::var_os("CHEAT_STAR_GUI_HEX_WHOLE_FIXTURE").is_some() {
        let hex_val = AtomicI32::new(40);
        let fp_val = AtomicI64::new(1_234_567); // 12.34567
        println!(
            "\nready {} {}",
            hex_val.as_ptr() as usize,
            fp_val.as_ptr() as usize
        );
        let mut out = std::io::stdout().lock();
        for line in std::io::stdin().lock().lines() {
            let line = line.unwrap();
            match line.trim() {
                "READ" => {
                    writeln!(out, "{} {}", hex_val.load(SeqCst), fp_val.load(SeqCst)).unwrap();
                    out.flush().unwrap();
                }
                "QUIT" => {
                    writeln!(out, "OK").unwrap();
                    out.flush().unwrap();
                    break;
                }
                _ => {}
            }
        }
        std::hint::black_box((&hex_val, &fp_val));
        return;
    }

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "desktop::tests::hex_and_whole_watches_preserve_semantics_in_gui_edit_and_freeze",
            "--nocapture",
        ])
        .env("CHEAT_STAR_GUI_HEX_WHOLE_FIXTURE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let (hex_addr, fp_addr) = lines
        .by_ref()
        .map(Result::unwrap)
        .find_map(|s| {
            let rest = s.strip_prefix("ready ")?;
            let (a, b) = rest.split_once(' ')?;
            Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?))
        })
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut child_read = || {
        writeln!(stdin, "READ").unwrap();
        stdin.flush().unwrap();
        lines.next().unwrap().unwrap()
    };

    let xml = format!(
        r#"<CheatTable><CheatEntries>
  <CheatEntry><ID>1</ID><Description>"HexNum"</Description><VariableType>4 Bytes</VariableType><ShowAsHex>1</ShowAsHex><Address>{hex_addr:X}</Address></CheatEntry>
  <CheatEntry><ID>2</ID><Description>"WholeFp"</Description><VariableType>Custom</VariableType><CustomType>CK3 Whole Number</CustomType><Address>{fp_addr:X}</Address></CheatEntry>
</CheatEntries></CheatTable>"#
    );

    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    app.scanner.hidden = true;
    let process = cheat_star::scan::Process::by_pid(child.id()).unwrap();
    app.scanner.session = Some(std::sync::Arc::new(process.attach_writable().unwrap()));
    let mut editor = Editor::new(Table::parse(xml).unwrap(), None);
    let w0 = editor.table.watch(0).unwrap();
    let w1 = editor.table.watch(1).unwrap();
    editor.watches.bind(app.scanner.session.as_ref());
    editor.watches.add(0, w0);
    editor.watches.add(1, w1);
    app.doc = Some(editor);

    // Wait for both watch samples.
    for _ in 0..200 {
        frame(&ctx, &mut app, vec![]);
        let w = &app.doc.as_ref().unwrap().watches;
        if w.value(0) == Some("00000028") && w.value(1) == Some("12") {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    {
        let w = &app.doc.as_ref().unwrap().watches;
        assert_eq!(w.value(0), Some("00000028"));
        assert_eq!(w.editable(0), Some("00000028"));
        assert_eq!(w.value(1), Some("12"));
        assert_eq!(w.editable(1), Some("12.34567"));
    }

    // Freeze entry 0 (HexNum) directly using default editable value ("00000028" -> 40, NOT decimal 28).
    click(&ctx, &mut app, "HexNum");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Freeze");
    frame(&ctx, &mut app, vec![]);
    assert_eq!(child_read(), "40 1234567");

    // Select entry 1 (WholeFp) and click Freeze directly: must preserve 12.34567 (NOT truncate to 12).
    click(&ctx, &mut app, "WholeFp");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Freeze");
    frame(&ctx, &mut app, vec![]);
    assert_eq!(child_read(), "40 1234567");

    // write_live on already-frozen entry updates frozen value cleanly in a single write.
    {
        let doc = app.doc.as_mut().unwrap();
        let k0 = doc.table.entries[0].key();
        let plan0 = doc.table.watch(0).unwrap();
        doc.watches.write_live(k0, &plan0, "FF").unwrap();
        assert_eq!(doc.watches.frozen_value(k0).as_deref(), Some("FF"));
    }
    assert_eq!(child_read(), "255 1234567");

    writeln!(stdin, "QUIT").unwrap();
    stdin.flush().unwrap();
    assert_eq!(lines.next().unwrap().unwrap(), "OK");
    assert!(child.wait().unwrap().success());
}

#[test]
#[cfg(target_os = "linux")]
fn frozen_entry_hygiene_across_reorder_delete_group_edit_and_save_copy() {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
        sync::atomic::{AtomicI32, Ordering::SeqCst},
    };

    if std::env::var_os("CHEAT_STAR_GUI_HYGIENE_FIXTURE").is_some() {
        let pair = [AtomicI32::new(100), AtomicI32::new(200)];
        println!("\nready {}", pair[0].as_ptr() as usize);
        let mut out = std::io::stdout().lock();
        for line in std::io::stdin().lock().lines() {
            let line = line.unwrap();
            match line.trim() {
                "READ" => {
                    writeln!(out, "{} {}", pair[0].load(SeqCst), pair[1].load(SeqCst)).unwrap();
                    out.flush().unwrap();
                }
                "QUIT" => {
                    writeln!(out, "OK").unwrap();
                    out.flush().unwrap();
                    break;
                }
                _ => {}
            }
        }
        std::hint::black_box(&pair);
        return;
    }

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "desktop::tests::frozen_entry_hygiene_across_reorder_delete_group_edit_and_save_copy",
            "--nocapture",
        ])
        .env("CHEAT_STAR_GUI_HYGIENE_FIXTURE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let base = lines
        .by_ref()
        .map(Result::unwrap)
        .find_map(|s| s.strip_prefix("ready ").and_then(|v| v.parse::<u64>().ok()))
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();

    // Row 0: Group with base address `{base:X}`
    // Row 1: relative child `+4` (points to pair[1])
    // Row 2: direct duplicate 1 (`{base:X}`)
    // Row 3: direct duplicate 2 (`{base:X}` — identical Watch to Row 2)
    let xml = format!(
        r#"<CheatTable><CheatEntries>
  <CheatEntry>
    <ID>1</ID><Description>"Parent"</Description><GroupHeader>1</GroupHeader><Address>{base:X}</Address>
    <CheatEntries>
      <CheatEntry><ID>2</ID><Description>"RelChild"</Description><VariableType>4 Bytes</VariableType><Address>+4</Address></CheatEntry>
    </CheatEntries>
  </CheatEntry>
  <CheatEntry><ID>3</ID><Description>"DupA"</Description><VariableType>4 Bytes</VariableType><Address>{base:X}</Address></CheatEntry>
  <CheatEntry><ID>4</ID><Description>"DupB"</Description><VariableType>4 Bytes</VariableType><Address>{base:X}</Address></CheatEntry>
</CheatEntries></CheatTable>"#
    );

    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    app.scanner.hidden = true;
    let process = cheat_star::scan::Process::by_pid(child.id()).unwrap();
    app.scanner.session = Some(std::sync::Arc::new(process.attach_writable().unwrap()));
    app.doc = Some(Editor::new(Table::parse(xml).unwrap(), None));
    frame(&ctx, &mut app, vec![]);

    // Freeze RelChild (row 1) and DupB (row 3), leaving DupA (row 2) unfrozen.
    {
        let doc = app.doc.as_mut().unwrap();
        let k1 = doc.table.entries[1].key();
        let w1 = doc.table.watch(1).unwrap();
        doc.watches.add(1, w1.clone());
        doc.watches.freeze(k1, w1, "222".into()).unwrap();

        let k3 = doc.table.entries[3].key();
        let w3 = doc.table.watch(3).unwrap();
        doc.watches.add(3, w3.clone());
        doc.watches.freeze(k3, w3, "333".into()).unwrap();
    }

    // 1. Reorder: move DupB (row 3) up above DupA (row 2).
    // Now row 2 is DupB (old key 3, frozen) and row 3 is DupA (old key 2, unfrozen).
    {
        let doc = app.doc.as_mut().unwrap();
        doc.selected = Some(3);
        doc.execute_command(organize::Command::Arrange(cheat_star::Arrange::Up))
            .unwrap();
        assert_eq!(doc.table.entries[2].description.value, "DupB");
        assert_eq!(doc.table.entries[3].description.value, "DupA");
        assert!(doc.watches.is_frozen(doc.table.entries[2].key()));
        assert!(!doc.watches.is_frozen(doc.table.entries[3].key()));
        assert_eq!(doc.watches.frozen_count(), 2);
    }

    // 2. Save copy re-parses the XML and renumbers all entry keys to 0..4.
    // DupB (now at row 2, new key 2) must stay frozen and DupA (row 3, new key 3) must NOT gain a freeze!
    let dir = tempfile::tempdir().unwrap();
    app.save_to(dir.path().join("saved.CT"));
    assert!(app.error.is_none(), "{:?}", app.error);
    {
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.table.entries[1].key(), 1);
        assert_eq!(doc.table.entries[2].key(), 2);
        assert_eq!(doc.table.entries[3].key(), 3);
        assert_eq!(doc.table.entries[2].description.value, "DupB");
        assert_eq!(doc.table.entries[3].description.value, "DupA");
        assert!(doc.watches.is_frozen(doc.table.entries[1].key()));
        assert_eq!(
            doc.watches
                .frozen_value(doc.table.entries[1].key())
                .as_deref(),
            Some("222")
        );
        assert!(doc.watches.is_frozen(doc.table.entries[2].key()));
        assert_eq!(
            doc.watches
                .frozen_value(doc.table.entries[2].key())
                .as_deref(),
            Some("333")
        );
        assert!(!doc.watches.is_frozen(doc.table.entries[3].key()));
        assert_eq!(doc.watches.frozen_count(), 2);
    }

    // 3. Clearing the parent Group's base address in the Inspector invalidates
    // the watched & frozen relative child (row 1) despite the Group early return.
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Parent");
    frame(&ctx, &mut app, vec![]);
    let parent_addr = format!("{base:X}");
    click(&ctx, &mut app, &parent_addr);
    shortcut(&ctx, &mut app, Key::A, Modifiers::COMMAND);
    shortcut(&ctx, &mut app, Key::Backspace, Modifiers::NONE);
    frame(&ctx, &mut app, vec![]);
    {
        let doc = app.doc.as_ref().unwrap();
        assert!(doc.table.entries[0].address.value.is_empty());
        assert!(!doc.watches.contains(1));
        assert!(!doc.watches.is_frozen(doc.table.entries[1].key()));
        assert!(doc.watches.is_frozen(doc.table.entries[2].key()));
        assert_eq!(doc.watches.frozen_count(), 1);
    }

    // 4. Editing a direct frozen entry's address in the Inspector unfreezes it.
    click(&ctx, &mut app, "DupB");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, &parent_addr);
    frame(&ctx, &mut app, vec![Event::Text("0".into())]);
    frame(&ctx, &mut app, vec![]);
    {
        let doc = app.doc.as_ref().unwrap();
        assert!(!doc.watches.is_frozen(doc.table.entries[2].key()));
        assert_eq!(doc.watches.frozen_count(), 0);
    }

    // 5. Removing a newly added frozen entry clears its freeze.
    app.transfer(vec![Record::direct(
        "TempFrozen".into(),
        cheat_star::Address {
            location: base,
            kind: Kind::I32,
            bytes: 4,
        },
    )]);
    frame(&ctx, &mut app, vec![]);
    {
        let doc = app.doc.as_mut().unwrap();
        let last = doc.table.entries.len() - 1;
        let key = doc.table.entries[last].key();
        let plan = doc.table.watch(last).unwrap();
        doc.watches.freeze(key, plan, "444".into()).unwrap();
        assert_eq!(doc.watches.frozen_count(), 1);
    }
    click(&ctx, &mut app, "Remove new entry");
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.doc.as_ref().unwrap().watches.frozen_count(), 0);

    writeln!(stdin, "QUIT").unwrap();
    stdin.flush().unwrap();
    assert_eq!(lines.next().unwrap().unwrap(), "OK");
    assert!(child.wait().unwrap().success());
}

#[test]
#[cfg(target_os = "linux")]
fn pointer_scanner_dialog_finds_static_chain_and_adds_to_table() {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
        sync::atomic::{AtomicI32, AtomicUsize, Ordering::SeqCst},
        time::Duration,
    };

    static GUI_PTR_ROOT: AtomicUsize = AtomicUsize::new(0);

    #[repr(C)]
    struct GuiInner {
        pad: [u64; 3],
        value: AtomicI32,
    }
    #[repr(C)]
    struct GuiOuter {
        pad: [u64; 4],
        mid: *mut GuiInner,
    }

    if std::env::var_os("CHEAT_STAR_GUI_PTR_FIXTURE").is_some() {
        let inner = Box::new(GuiInner {
            pad: [0x1111_2222_3333_4444; 3],
            value: AtomicI32::new(555),
        });
        let outer = Box::new(GuiOuter {
            pad: [0x5555_6666_7777_8888; 4],
            mid: std::ptr::from_ref(&*inner).cast_mut(),
        });
        GUI_PTR_ROOT.store(std::ptr::from_ref(&*outer) as usize, SeqCst);
        std::hint::black_box(&GUI_PTR_ROOT);
        let target = std::ptr::from_ref(&inner.value) as usize;
        println!("\nready {target:x}");
        let mut out = std::io::stdout().lock();
        for line in std::io::stdin().lock().lines() {
            if line.unwrap().trim() == "QUIT" {
                writeln!(out, "OK").unwrap();
                out.flush().unwrap();
                break;
            }
        }
        std::hint::black_box((&*outer, &*inner));
        return;
    }

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "desktop::tests::pointer_scanner_dialog_finds_static_chain_and_adds_to_table",
            "--nocapture",
        ])
        .env("CHEAT_STAR_GUI_PTR_FIXTURE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let target = lines
        .by_ref()
        .map(Result::unwrap)
        .find_map(|s| {
            s.strip_prefix("ready ")
                .and_then(|v| u64::from_str_radix(v.trim(), 16).ok())
        })
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();

    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    let process = cheat_star::scan::Process::by_pid(child.id()).unwrap();
    let session = std::sync::Arc::new(process.attach().unwrap());
    app.scanner.session = Some(session.clone());
    app.scanner.open_pointer_scanner(target, Kind::I32);

    frame(&ctx, &mut app, vec![]);
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Pointer scanner").is_some());
    assert!(label(&out, "Scan").is_some());

    click(&ctx, &mut app, "Scan");
    for _ in 0..400 {
        let out = frame(&ctx, &mut app, vec![]);
        if label(&out, "Add to table").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let out = frame(&ctx, &mut app, vec![]);
    assert!(
        label(&out, "Add to table").is_some(),
        "expected pointer scan results with Add to table button"
    );

    click(&ctx, &mut app, "Add to table");
    frame(&ctx, &mut app, vec![]);

    let doc = app.doc.as_ref().expect("table created when adding pointer");
    assert_eq!(doc.table.entries.len(), 1);
    let entry = &doc.table.entries[0];
    assert!(
        !entry.offsets.is_empty(),
        "expected <Offsets> on pointer entry: {entry:?}"
    );
    let xml = doc.table.to_xml().unwrap();
    assert!(xml.contains("<Offsets><Offset>"), "{xml}");
    let plan = Table::parse(xml).unwrap().watch(0).unwrap();
    let reading = session
        .observe(&[&plan], &Default::default())
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!(reading.location, target);
    assert_eq!(reading.value, "555");

    writeln!(stdin, "QUIT").unwrap();
    stdin.flush().unwrap();
    assert_eq!(lines.next().unwrap().unwrap(), "OK");
    assert!(child.wait().unwrap().success());
}

#[test]
#[cfg(target_os = "linux")]
fn auto_attach_session_bar_and_smart_memory_browser_at_760x480() {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
        sync::atomic::AtomicI32,
        time::Duration,
    };

    if std::env::var_os("CHEAT_STAR_GUI_AUTO_ATTACH_FIXTURE").is_some() {
        let marker = AtomicI32::new(713_942_875);
        println!("\nready {}", marker.as_ptr() as usize);
        let mut out = std::io::stdout().lock();
        for line in std::io::stdin().lock().lines() {
            if line.unwrap().trim() == "QUIT" {
                writeln!(out, "OK").unwrap();
                out.flush().unwrap();
                break;
            }
        }
        std::hint::black_box(&marker);
        return;
    }

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "desktop::tests::auto_attach_session_bar_and_smart_memory_browser_at_760x480",
            "--nocapture",
        ])
        .env("CHEAT_STAR_GUI_AUTO_ATTACH_FIXTURE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let _addr = lines
        .by_ref()
        .map(Result::unwrap)
        .find_map(|s| s.strip_prefix("ready ").and_then(|v| v.parse::<u64>().ok()))
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let pid = child.id();

    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);

    // Select process from the Process picker -> attaches immediately in ReadOnly without "Use for table".
    click(&ctx, &mut app, "Select a game");
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![Event::Text(pid.to_string())]);
    shortcut(&ctx, &mut app, Key::Enter, Modifiers::NONE);

    let out = frame(&ctx, &mut app, vec![]);
    let session = app
        .scanner
        .session
        .as_ref()
        .expect("process selection must attach immediately");
    assert_eq!(session.process().pid, pid);
    assert!(!session.is_writable(), "initial attach must stay ReadOnly");
    assert!(label(&out, "Use for table").is_none());
    assert!(label(&out, "Read only").is_some());
    assert!(label(&out, "Enable writes").is_some());
    assert!(label(&out, "Memory browser").is_some());

    // Hide Scanner -> Live Session Bar STILL shows Memory browser and Enable writes at 760x480!
    click(&ctx, &mut app, "Scanner");
    let out = frame(&ctx, &mut app, vec![]);
    assert!(app.scanner.hidden);
    assert!(label(&out, "Memory browser").is_some());
    assert!(label(&out, "Enable writes").is_some());

    // Clicking Memory browser with no address auto-resolves a real readable/executable address!
    click(&ctx, &mut app, "Memory browser");
    assert!(app.scanner.viewer.is_open());
    for _ in 0..300 {
        let out = frame(&ctx, &mut app, vec![]);
        if label(&out, "Add to table").is_some() && label(&out, "ASCII").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Memory viewer").is_some());
    assert!(label(&out, "ASCII").is_some());
    assert!(label(&out, "Add to table").is_some());

    // Switching to Disassembly immediately decodes real instructions at that smart default address!
    click(&ctx, &mut app, "Disassembly");
    for _ in 0..300 {
        let out = frame(&ctx, &mut app, vec![]);
        if label(&out, "Instruction").is_some() && label(&out, "Follow target").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Instruction").is_some());
    assert!(label(&out, "Follow target").is_some());

    writeln!(stdin, "QUIT").unwrap();
    stdin.flush().unwrap();
    assert_eq!(lines.next().unwrap().unwrap(), "OK");
    assert!(child.wait().unwrap().success());
}

#[test]
#[cfg(target_os = "linux")]
fn scan_result_change_value_with_quick_consent_edits_live_memory() {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
        sync::atomic::{AtomicI32, Ordering::SeqCst},
        time::Duration,
    };

    if std::env::var_os("CHEAT_STAR_GUI_SCAN_EDIT_FIXTURE").is_some() {
        let score = AtomicI32::new(713_942_875);
        println!("\nready {}", score.as_ptr() as usize);
        let mut out = std::io::stdout().lock();
        for line in std::io::stdin().lock().lines() {
            let line = line.unwrap();
            match line.trim() {
                "READ" => {
                    writeln!(out, "{}", score.load(SeqCst)).unwrap();
                    out.flush().unwrap();
                }
                "QUIT" => {
                    writeln!(out, "OK").unwrap();
                    out.flush().unwrap();
                    break;
                }
                _ => {}
            }
        }
        std::hint::black_box(&score);
        return;
    }

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "desktop::tests::scan_result_change_value_with_quick_consent_edits_live_memory",
            "--nocapture",
        ])
        .env("CHEAT_STAR_GUI_SCAN_EDIT_FIXTURE", "1")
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
    let mut stdin = child.stdin.take().unwrap();
    let mut child_read = || {
        writeln!(stdin, "READ").unwrap();
        stdin.flush().unwrap();
        lines.next().unwrap().unwrap()
    };
    let pid = child.id();

    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);

    // Select process -> immediate ReadOnly attach, type value, run First scan.
    click(&ctx, &mut app, "Select a game");
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![Event::Text(pid.to_string())]);
    shortcut(&ctx, &mut app, Key::Enter, Modifiers::NONE);
    frame(&ctx, &mut app, vec![Event::Text("713942875".into())]);
    click(&ctx, &mut app, "First scan");
    for _ in 0..400 {
        frame(&ctx, &mut app, vec![]);
        if !app.scanner.busy() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.scanner.session.as_ref().unwrap().is_writable());

    // Focus our target scan hit by clicking its address, then verify "Change value" is visible in ReadOnly.
    let hex = format!("{address:X}");
    click(&ctx, &mut app, &hex);
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Change value").is_some());

    // Clicking "Change value" while ReadOnly opens the QuickConsent modal and does NOT write yet.
    click(&ctx, &mut app, "Change value");
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Enable writes?").is_some());
    assert!(label(&out, "Enable writes & edit").is_some());
    assert!(label(&out, "Cancel").is_some());
    assert!(!app.scanner.session.as_ref().unwrap().is_writable());
    assert!(!app.scanner.viewer.is_open());
    assert_eq!(child_read(), "713942875");

    // Cancel keeps ReadOnly and leaves memory untouched.
    click(&ctx, &mut app, "Cancel");
    for _ in 0..5 {
        frame(&ctx, &mut app, vec![]);
    }
    assert!(!app.scanner.session.as_ref().unwrap().is_writable());
    assert!(!app.scanner.viewer.is_open());

    // Wait for visible Current value sample ("713942875"), then double-click the Current value column (cols[1], leftmost of Current & At scan)!
    let mut current_pos = None;
    for _ in 0..200 {
        let out = frame(&ctx, &mut app, vec![]);
        if let Some(hy) = label(&out, &hex).map(|p| p.y) {
            let mut row_vals: Vec<Pos2> = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    Shape::Text(t)
                        if t.galley.text() == "713942875"
                            && (t.pos.y + t.galley.size().y * 0.5 - hy).abs() < 12. =>
                    {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .collect();
            if row_vals.len() >= 2 {
                row_vals.sort_by(|a, b| a.x.total_cmp(&b.x));
                current_pos = Some(row_vals[0]);
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let val_pos = current_pos.expect("sampled Current value cell for target hit");
    for _ in 0..2 {
        click_at(
            &ctx,
            &mut app,
            val_pos,
            egui::PointerButton::Primary,
            Modifiers::NONE,
        );
    }
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Enable writes & edit").is_some());
    click(&ctx, &mut app, "Cancel");
    frame(&ctx, &mut app, vec![]);

    // Right-click scan hit -> "Change value" is always present even in ReadOnly -> confirm switches to ReadWrite and opens editor!
    click_with(&ctx, &mut app, &hex, egui::PointerButton::Secondary);
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Change value").is_some());
    let mut top = out;
    top.shapes.reverse();
    let menu_change_pos = label(&top, "Change value").unwrap();
    click_at(
        &ctx,
        &mut app,
        menu_change_pos,
        egui::PointerButton::Primary,
        Modifiers::NONE,
    );
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Enable writes & edit").is_some());

    click(&ctx, &mut app, "Enable writes & edit");
    for _ in 0..400 {
        let out = frame(&ctx, &mut app, vec![]);
        if app
            .scanner
            .session
            .as_ref()
            .is_some_and(|s| s.is_writable())
            && label(&out, "Write value").is_some()
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.scanner.session.as_ref().unwrap().is_writable());
    assert!(app.scanner.viewer.is_open());

    // Value edit input is already focused: type new value and press Write value!
    frame(&ctx, &mut app, vec![Event::Text("987654".into())]);
    click(&ctx, &mut app, "Write value");
    frame(&ctx, &mut app, vec![]);
    assert_eq!(child_read(), "987654");

    writeln!(stdin, "QUIT").unwrap();
    stdin.flush().unwrap();
    assert_eq!(lines.next().unwrap().unwrap(), "OK");
    assert!(child.wait().unwrap().success());
}

#[test]
fn delete_saved_entry_and_undo_work_from_gui() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Explore the example");
    frame(&ctx, &mut app, vec![]);
    let initial_len = app.doc.as_ref().unwrap().table.entries.len();
    // Delete a saved entry via context menu ("Delete").
    click_with(&ctx, &mut app, "Energy", egui::PointerButton::Secondary);
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Delete");
    frame(&ctx, &mut app, vec![]);
    assert_eq!(
        app.doc.as_ref().unwrap().table.entries.len(),
        initial_len - 1
    );
    assert!(app.doc.as_ref().unwrap().table.changed());
    // Ctrl+Z restores the deleted saved entry losslessly.
    shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.doc.as_ref().unwrap().table.entries.len(), initial_len);
    assert!(!app.doc.as_ref().unwrap().table.changed());
    // Delete via keyboard Delete key and undo again.
    shortcut(&ctx, &mut app, Key::Delete, Modifiers::NONE);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(
        app.doc.as_ref().unwrap().table.entries.len(),
        initial_len - 1
    );
    shortcut(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.doc.as_ref().unwrap().table.entries.len(), initial_len);
    assert!(!app.doc.as_ref().unwrap().table.changed());
}

/// Pointer entries of an original table: their values appear at once, and a
/// double-click asks for a new one or says why there is none.
#[test]
#[cfg(target_os = "linux")]
fn table_values_appear_at_once_and_double_click_asks_for_a_new_one() {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
        sync::atomic::{AtomicI32, AtomicUsize},
        time::Duration,
    };
    if std::env::var_os("CHEAT_STAR_GUI_POINTER_FIXTURE").is_some() {
        let value = AtomicI32::new(77);
        let pointer = AtomicUsize::new(value.as_ptr() as usize);
        let null = AtomicUsize::new(0);
        println!(
            "\nready {:X} {:X} {:X}",
            value.as_ptr() as usize,
            pointer.as_ptr() as usize,
            null.as_ptr() as usize
        );
        let _ = std::io::stdin().lock().lines().next();
        std::hint::black_box((&value, &pointer, &null));
        return;
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "desktop::tests::table_values_appear_at_once_and_double_click_asks_for_a_new_one",
            "--nocapture",
        ])
        .env("CHEAT_STAR_GUI_POINTER_FIXTURE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let ready = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(Result::unwrap)
        .find_map(|line| line.strip_prefix("ready ").map(str::to_owned))
        .unwrap();
    let words: Vec<_> = ready.split(' ').collect();
    let [value, pointer, null] = words[..] else {
        panic!("{ready}");
    };
    let process = cheat_star::scan::Process::by_pid(child.id()).unwrap();
    // Wine makes the data of old games executable.
    process
        .attach_writable_with_policy(cheat_star::scan::WritePolicy::CodePatch)
        .unwrap()
        .protect_memory(
            u64::from_str_radix(value, 16).unwrap() & !0xFFF,
            4096,
            cheat_star::scan::RemoteProt::ReadWriteExec,
        )
        .unwrap();
    let entry = |id: u32, name: &str, address: &str| {
        format!(
            r#"<CheatEntry><ID>{id}</ID><Description>"{name}"</Description><VariableType>4 Bytes</VariableType><Address>{address}</Address><Offsets><Offset>0</Offset></Offsets></CheatEntry>"#
        )
    };
    let xml = format!(
        "<CheatTable><CheatEntries>{}{}</CheatEntries></CheatTable>",
        entry(1, "Health", pointer),
        entry(2, "Experience", null)
    );
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    app.scanner.hidden = true;
    app.doc = Some(Editor::new(Table::parse(xml).unwrap(), None));
    frame(&ctx, &mut app, vec![]);
    app.scanner.session = Some(std::sync::Arc::new(process.attach().unwrap()));
    let wait = |app: &mut App, text: &str| {
        for _ in 0..400 {
            if let Some(at) = label(&frame(&ctx, app, vec![]), text) {
                return at;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{text} not shown");
    };
    let double_click = |app: &mut App, at: Pos2| {
        // Not a triple click together with the one before. Time advances by 1/60 s
        // in each frame.
        for _ in 0..45 {
            frame(&ctx, app, vec![]);
        }
        for _ in 0..2 {
            click_at(&ctx, app, at, egui::PointerButton::Primary, Modifiers::NONE);
        }
        frame(&ctx, app, vec![]);
    };
    let value = wait(&mut app, "77");
    let unavailable = wait(&mut app, "Unavailable");

    // Read-only: ask for permission, then for the value.
    double_click(&mut app, value);
    click(&ctx, &mut app, "Enable writes & edit");
    wait(&mut app, "Change value");
    frame(&ctx, &mut app, vec![Event::Text("1234".into())]);
    click(&ctx, &mut app, "Apply");
    wait(&mut app, "1234");
    assert!(app.doc.as_ref().unwrap().batch_edit.is_none());

    // Already writable: ask at once, and accept Enter.
    double_click(&mut app, value);
    frame(&ctx, &mut app, vec![Event::Text("55".into())]);
    assert!(app.doc.as_ref().unwrap().batch_edit.is_some());
    shortcut(&ctx, &mut app, Key::Enter, Modifiers::NONE);
    wait(&mut app, "55");

    // The pointer leads nowhere: the dialog opens and gives the reason.
    double_click(&mut app, unavailable);
    let out = frame(&ctx, &mut app, vec![]);
    assert!(label(&out, "Change value").is_some());
    let null = format!("Null pointer at {null}");
    assert!(label(&out, &null).is_some());
    child.kill().unwrap();
    child.wait().unwrap();
}

#[cfg(target_os = "linux")]
#[inline(never)]
fn template_fixture_a(value: i32) -> i32 {
    std::hint::black_box(value).wrapping_add(1)
}

#[cfg(target_os = "linux")]
#[inline(never)]
fn template_fixture_b(value: i32) -> i32 {
    std::hint::black_box(value).wrapping_mul(3)
}

/// Two templates of the same table, from the request to the running scripts,
/// switched off in both orders. They used to share the name `INJECT`, which
/// left a jump into freed memory.
#[test]
#[cfg(target_os = "linux")]
fn injection_templates_and_group_windows_work_from_the_gui() {
    use cheat_star::{
        compat::InjectionKind,
        scan::{AccessedAddressEntry, Launched, WatchRegisters, WritePolicy},
    };
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
        sync::Arc,
        time::Duration,
    };

    if std::env::var_os("CHEAT_STAR_GUI_TEMPLATE_FIXTURE").is_some() {
        let team = [0x1122_3344_u32, 1, 0x1122_3344, 2];
        let (a, b) = (
            template_fixture_a as *const () as usize,
            template_fixture_b as *const () as usize,
        );
        println!("\nready {a:x} {b:x} {:x}", team.as_ptr() as usize);
        for line in std::io::stdin().lock().lines() {
            let value: i32 = line.unwrap().parse().unwrap();
            println!(
                "{} {}",
                template_fixture_a(value),
                template_fixture_b(value)
            );
        }
        std::hint::black_box(&team);
        return;
    }

    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "desktop::tests::injection_templates_and_group_windows_work_from_the_gui",
            "--nocapture",
        ])
        .env("CHEAT_STAR_GUI_TEMPLATE_FIXTURE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut target = Launched::spawn(&mut command).unwrap();
    let mut lines = BufReader::new(target.child_mut().stdout.take().unwrap()).lines();
    let at: Vec<u64> = lines
        .by_ref()
        .map(Result::unwrap)
        .find_map(|s| {
            let rest = s.strip_prefix("ready ")?;
            rest.split(' ')
                .map(|n| u64::from_str_radix(n, 16).ok())
                .collect()
        })
        .unwrap();
    let mut stdin = target.child_mut().stdin.take().unwrap();
    let mut call = || {
        writeln!(stdin, "5").unwrap();
        lines.next().expect("the target crashed").unwrap()
    };
    assert_eq!(call(), "6 15");
    let session = Arc::new(
        target
            .attach_writable_with_policy(WritePolicy::CodePatch)
            .unwrap(),
    );

    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    app.scanner.session = Some(Arc::clone(&session));
    app.doc = Some(Editor::new(Table::empty(), None));
    let wait = |app: &mut App, what: &str, done: &dyn Fn(&App, &FullOutput) -> bool| {
        for _ in 0..2000 {
            let out = frame(&ctx, app, vec![]);
            if done(app, &out) {
                return out;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("timeout: {what}");
    };
    let text = |out: &FullOutput, part: &str| {
        out.shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text().contains(part)))
    };

    // A template that becomes ready while a script is open waits for it.
    app.request_injection_template(&ctx, Arc::clone(&session), at[0], InjectionKind::Aob);
    app.doc
        .as_mut()
        .unwrap()
        .open_new_script_with("Mine".into(), "// unsaved work".into());
    frame(&ctx, &mut app, vec![]);
    for _ in 0..60 {
        assert!(text(&frame(&ctx, &mut app, vec![]), "// unsaved work"));
        std::thread::sleep(Duration::from_millis(5));
    }
    app.doc.as_mut().unwrap().script_dialog = None;

    for (index, address) in [at[0], at[1]].into_iter().enumerate() {
        if index == 1 {
            app.request_injection_template(&ctx, Arc::clone(&session), address, InjectionKind::Aob);
            let out = frame(&ctx, &mut app, vec![]);
            assert!(label(&out, "Preparing injection template…").is_some());
        }
        wait(&mut app, "template", &|app, _| {
            app.doc.as_ref().unwrap().script_dialog.is_some()
        });
        click(&ctx, &mut app, "Apply");
        assert_eq!(app.doc.as_ref().unwrap().table.entries.len(), index + 1);
    }

    click(&ctx, &mut app, "Allow scripts");
    let toggle = |app: &mut App, index: usize, on: bool| {
        let doc = app.doc.as_mut().unwrap();
        let key = doc.table.entries[index].key();
        doc.scripts.toggle(&ctx, &doc.table, index).unwrap();
        wait(app, "script", &|app, _| {
            !app.doc.as_ref().unwrap().scripts.busy()
        });
        let scripts = &app.doc.as_ref().unwrap().scripts;
        assert_eq!(scripts.is_active(key), on, "{:?}", scripts.error(key));
    };
    for first in [0, 1] {
        for index in [0, 1] {
            toggle(&mut app, index, true);
            assert_eq!(call(), "6 15");
        }
        for index in [first, 1 - first] {
            toggle(&mut app, index, false);
            assert_eq!(call(), "6 15");
        }
    }

    // A request for a process that is no longer attached is dropped.
    app.request_injection_template(&ctx, Arc::clone(&session), at[0], InjectionKind::Aob);
    app.scanner.session = None;
    frame(&ctx, &mut app, vec![]);
    assert!(app.template_request.is_none());
    app.scanner.session = Some(Arc::clone(&session));

    // The two windows open and work at the minimum size in both languages.
    let entry = |base: u64| AccessedAddressEntry {
        address: base + 4,
        base: Some(base),
        count: 1,
        last_tid: 1,
        registers: WatchRegisters {
            rdi: base,
            ..Default::default()
        },
    };
    for (language, waiting, copy, note) in [
        (
            i18n::Language::English,
            "Waiting for instruction executions…",
            "Copy cmp",
            "With a single item in a group almost every difference looks constant.",
        ),
        (
            i18n::Language::Italian,
            "In attesa dell’esecuzione dell’istruzione…",
            "Copia cmp",
            "Con un solo elemento in un gruppo quasi ogni differenza sembra costante.",
        ),
    ] {
        app.settings.test_language(language);
        app.scanner
            .start_instruction_access(Arc::clone(&session), at[0]);
        wait(&mut app, waiting, &|_, out| label(out, waiting).is_some());
        app.scanner.insn_access.close();
        app.scanner.commonality.open(
            "mov [rdi+4],esi".into(),
            vec![entry(at[2])],
            vec![entry(at[2] + 8)],
        );
        // The register is chosen by itself, so the comparison is offered.
        let out = wait(&mut app, "cmp", &|_, out| text(out, "[rdi+4], 1"));
        assert!(label(&out, copy).is_some());
        assert!(label(&out, note).is_some());
        app.scanner.commonality.reset();
        wait(&mut app, "detach", &|app, _| {
            !app.scanner.insn_access.is_busy()
        });
    }
}
