use super::*;
use crate::desktop::{
    EXAMPLE,
    tests::{click, frame, label, shortcut},
};
use cheat_star::scan::Kind;
use egui::{Event, Key, Modifiers};
use std::{
    fs,
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
};
use tempfile::tempdir;

fn start(dir: &Path) -> App {
    App::from_settings(Settings::from_path(
        Some(dir.join("settings.json")),
        crate::desktop::i18n::Language::Italian,
    ))
}

fn manager(app: &mut App, ctx: &Context) {
    frame(ctx, app, vec![]);
    shortcut(ctx, app, Key::P, Modifiers::COMMAND);
    frame(ctx, app, vec![]);
    let output = frame(ctx, app, vec![]);
    assert!(label(&output, "Progetti di gioco").is_some());
    assert!(label(&output, "Fine").is_some());
}

#[test]
fn link_and_reopen_from_the_project_manager() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let file = dir.join("risorse.CT");
    fs::write(&file, EXAMPLE).unwrap();
    let mut app = start(dir);
    app.open(file.clone());
    let ctx = Context::default();
    manager(&mut app, &ctx);
    click(&ctx, &mut app, "Nome del gioco");
    frame(&ctx, &mut app, vec![Event::Text("Partita 1".into())]);
    click(&ctx, &mut app, "Crea progetto");
    assert_eq!(app.settings.project_name(), Some("Partita 1"));
    assert_eq!(app.doc.as_ref().unwrap().path.as_ref(), Some(&file));
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Collega tabella aperta");
    click(&ctx, &mut app, "Fine");
    assert!(app.settings.history().is_empty());

    let mut app = start(dir);
    let ctx = Context::default();
    assert!(app.doc.is_none() && app.settings.project_name().is_none());
    manager(&mut app, &ctx);
    click(&ctx, &mut app, "Partita 1");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "risorse.CT");
    assert!(app.project_dialog.is_none());
    assert_eq!(app.settings.history(), std::slice::from_ref(&file));
    assert_eq!(app.doc.as_ref().unwrap().path.as_ref(), Some(&file));
}

#[test]
fn switching_requires_confirmation_and_cancel_keeps_edits() {
    let temp = tempdir().unwrap();
    let file = temp.path().join("demo.CT");
    fs::write(&file, EXAMPLE).unwrap();
    let mut app = start(temp.path());
    app.change_project(Change::Create("First".into()));
    app.change_project(Change::Leave);
    app.open(file);
    app.doc.as_mut().unwrap().table.entries[0].description.value = "changed".into();
    app.change_project(Change::Create("Second".into()));
    assert!(app.doc.as_ref().unwrap().table.changed());
    let ctx = Context::default();
    manager(&mut app, &ctx);
    for button in ["Annulla", "Scarta modifiche"] {
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "First");
        assert!(matches!(
            app.pending,
            Some(Pending::Project(Change::Switch(1)))
        ));
        assert_eq!(app.settings.project_name(), Some("Second"));
        assert!(app.doc.as_ref().unwrap().table.changed());
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, button);
        assert!(app.pending.is_none());
    }
    assert_eq!(app.settings.project_name(), Some("First"));
    assert!(app.doc.is_none());
}

#[test]
fn project_settings_history_and_global_defaults_are_independent() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let mut app = start(dir);
    let preset = Preset {
        kind: Kind::I16,
        unaligned: true,
        between: true,
        limit_mib: 94,
    };
    app.settings.remember(&dir.join("global.ct"));
    app.change_project(Change::Create("A".into()));
    app.scanner.load_preset(preset, "");
    app.scanner.hidden = true;
    let file = dir.join(std::ffi::OsStr::from_bytes(b"game\xff.CT"));
    fs::write(&file, EXAMPLE).unwrap();
    let project = &mut app.settings.projects.catalog.projects[0];
    project.link(&file).unwrap();
    project.link(&file).unwrap();
    app.open(file.clone());
    app.open(dir.join("missing.CT"));
    assert_eq!(app.settings.history(), std::slice::from_ref(&file));
    app.change_project(Change::Create("B".into()));
    assert!(app.settings.history().is_empty());
    assert!(app.scanner.preset() == Preset::default());
    assert!(!app.scanner.hidden);
    app.settings.remember(&dir.join("b.ct"));
    app.change_project(Change::Leave);
    assert_eq!(app.settings.history(), [dir.join("global.ct")]);
    assert_eq!(app.scanner.limit_mib, Some(512));
    let path = dir.join("projects.json");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let mut app = start(dir);
    assert!(!app.settings.projects.available(" a ", false));
    app.change_project(Change::Switch(1));
    assert!(app.scanner.preset() == preset);
    assert!(app.scanner.hidden);
    assert_eq!(app.settings.history(), std::slice::from_ref(&file));
    let ctx = Context::default();
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "⚙");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Ricorda le tabelle recenti");
    click(&ctx, &mut app, "Fine");
    let mut app = start(dir);
    assert!(app.settings.history().is_empty());
    assert!(
        app.settings
            .projects
            .catalog
            .projects
            .iter()
            .all(|p| p.recent.is_empty())
    );
    assert_eq!(
        app.settings.projects.catalog.projects[0].tables,
        std::slice::from_ref(&file)
    );
    app.change_project(Change::Switch(0));
    app.change_project(Change::Delete);
    assert_eq!(fs::read_to_string(file).unwrap(), EXAMPLE);
    assert_eq!(start(dir).settings.projects.catalog.projects.len(), 1);
}

#[test]
fn unreadable_or_future_catalog_is_preserved() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("projects.json");
    for bad in [
        "{",
        r#"{"version":2,"projects":[]}"#,
        r#"{"version":1,"projects":[{"name":"a"},{"name":" A "}]}"#,
    ] {
        fs::write(&path, bad).unwrap();
        let mut app = start(temp.path());
        assert!(app.settings.projects.read_error.is_some());
        app.settings.projects.dirty = true;
        app.settings.remember(&temp.path().join("game.ct"));
        app.settings.flush();
        assert_eq!(fs::read_to_string(&path).unwrap(), bad);
    }
}
