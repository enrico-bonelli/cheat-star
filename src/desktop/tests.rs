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

pub(crate) fn click(ctx: &Context, app: &mut App, text: &str) {
    click_with(ctx, app, text, egui::PointerButton::Primary);
}

pub(crate) fn click_with(ctx: &Context, app: &mut App, text: &str, button: egui::PointerButton) {
    modified_click(ctx, app, text, button, Modifiers::NONE);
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
    app.transfer(vec![Record {
        description: "Gold".into(),
        address: cheat_star::Address::parse("CAFE", Kind::I32, 1).unwrap(),
    }]);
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
#[cfg(feature = "dom6")]
#[ignore = "Requires one running native Dominions 6.40 game and DOM6_TABLE"]
fn live_dominions_table() {
    let ctx = Context::default();
    style(&ctx);
    let mut app = App::default();
    app.open(
        std::env::var_os("DOM6_TABLE")
            .expect("DOM6_TABLE must point to a compatible XML table")
            .into(),
    );
    assert!(app.doc.is_some(), "{:?}", app.error);
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Dominions 6");
    frame(&ctx, &mut app, vec![]);
    assert_eq!(cheat_star::dom6::Game::running().unwrap().len(), 1);
    click(&ctx, &mut app, "Connect");
    let out = frame(&ctx, &mut app, vec![]);
    let nation = app.live.current().expect("No nation connected");
    let doc = app.doc.as_ref().unwrap();
    for (resource, value) in cheat_star::dom6::RESOURCES.iter().zip(nation.values) {
        assert!(label(&out, &value.to_string()).is_some());
        let row = doc
            .table
            .entries
            .iter()
            .find(|e| e.description.value == *resource)
            .unwrap();
        let (display, location) = app.live.resource(row).unwrap();
        assert_eq!(display, value);
        assert_ne!(location, 0);
    }
    assert!(!doc.table.changed());
    let count = doc
        .table
        .entries
        .iter()
        .filter(|e| app.live.resource(e).is_some())
        .count();
    assert!(count >= 4);
    click(&ctx, &mut app, "Compatibility");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, &format!("Live {count}"));
    frame(&ctx, &mut app, vec![]);
    let report = frame(&ctx, &mut app, vec![]);
    assert!(label(&report, "Live").is_some());
    click(&ctx, &mut app, "Close");
    frame(&ctx, &mut app, vec![]);
    shortcut(&ctx, &mut app, Key::Comma, Modifiers::COMMAND);
    click(&ctx, &mut app, "Italiano");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Fine");
    let out = frame(&ctx, &mut app, vec![]);
    for name in ["Oro", "Gemme di fuoco", "Gemme d’aria", "Schiavi di sangue"] {
        assert!(label(&out, name).is_some(), "{name}");
    }
    click(&ctx, &mut app, "Disconnetti");
    assert!(app.live.current().is_none());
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
    assert!(label(&out, "Copy address").is_some());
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
            .map(|hex| Record {
                description: String::new(),
                address: cheat_star::Address::parse(hex, Kind::I32, 1).unwrap(),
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
