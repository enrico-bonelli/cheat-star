use super::*;
use crate::desktop::{
    App, EXAMPLE,
    settings::projects::Change,
    tests::{click, frame, label, shortcut},
};
use eframe::egui::{self, Key, Modifiers};
use std::{
    ffi::OsStr,
    os::unix::{
        ffi::OsStrExt,
        fs::{PermissionsExt, symlink},
    },
    time::{Duration, Instant},
};
use tempfile::tempdir;

fn start(dir: &Path) -> App {
    App::from_settings(Settings::from_path(
        Some(dir.join("settings.json")),
        crate::desktop::i18n::Language::Italian,
    ))
}

fn finish(d: &mut Dialog) {
    let start = Instant::now();
    while d.task.is_some() {
        d.poll();
        assert!(start.elapsed() < Duration::from_secs(8));
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn import_folder_search_and_refresh_duplicate_groups() {
    // The search also covers paths, and random names can contain a searched number.
    let mut names = std::iter::repeat_with(|| tempdir().unwrap());
    let dir = names
        .find(|d| !d.path().to_string_lossy().contains("12"))
        .unwrap();
    let root = dir.path();
    let sub = root.join("folder");
    fs::create_dir(&sub).unwrap();
    let first = root.join("alpha.CT");
    let second = sub.join("beta.cT");
    fs::write(&first, EXAMPLE).unwrap();
    fs::write(&second, EXAMPLE).unwrap();
    fs::write(sub.join("bad.ct"), "<bad>").unwrap();
    fs::write(root.join("note.xml"), EXAMPLE).unwrap();
    symlink(root, sub.join("cycle")).unwrap();
    symlink(&first, root.join("alias.CT")).unwrap();
    let mut d = Dialog::new(&start(root).settings);
    d.folder(root.into());
    finish(&mut d);
    assert_eq!(d.rows.len(), 3);
    assert_eq!(d.completed, 3);
    d.filter = Filter::Duplicates;
    assert_eq!(d.visible(), [0, 2]);
    assert_eq!(d.copies(0), [0, 2]);
    d.filter = Filter::Errors;
    assert_eq!(d.visible(), [1]);
    d.filter = Filter::All;
    for term in ["EnErgy", "Movement speed", "Float", "demo", "128", "12"] {
        d.query = term.into();
        assert_eq!(d.visible(), [0, 2], "{term}");
    }
    d.query = "FOLDER".into();
    assert_eq!(d.visible(), [1, 2]);
    let s = d.rows[0].summary.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(s.counts, [1, 2, 0, 0, 2]);
    assert!(s.lua);
    assert_eq!(
        s.matching_entries("eneRGy").collect::<Vec<_>>(),
        ["#11  Energy"]
    );
    assert_eq!(
        s.matching_entries("float").collect::<Vec<_>>(),
        ["#12  Movement speed"]
    );
    fs::write(&second, format!("{EXAMPLE}\n")).unwrap();
    d.refresh();
    finish(&mut d);
    d.filter = Filter::Duplicates;
    assert!(d.visible().is_empty());
    assert_eq!(fs::read_to_string(&first).unwrap(), EXAMPLE);
}

#[test]
fn favorites_are_persistent_and_removal_leaves_files_and_links() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let path = root.join(OsStr::from_bytes(b"demo\xff.CT"));
    fs::write(&path, EXAMPLE).unwrap();
    let mut app = start(root);
    app.change_project(Change::Create("Campaign".into()));
    app.settings.projects.link_active(&path).unwrap();
    let mut d = Dialog::new(&app.settings);
    finish(&mut d);
    d.query = "campaign".into();
    assert_eq!(d.visible(), [0]);
    d.add(vec![path.clone(), path.clone()]).unwrap();
    finish(&mut d);
    assert_eq!(d.rows.len(), 1);
    d.toggle(0).unwrap();
    let file = root.join("library.json");
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let json = fs::read_to_string(&file).unwrap();
    assert!(!json.contains("Energy") && !json.contains("Lua") && !json.contains("Campaign"));
    let mut d = Dialog::new(&start(root).settings);
    d.filter = Filter::Favorites;
    assert_eq!(d.visible(), [0]);
    assert_eq!(d.rows[0].path, path);
    d.remove(0).unwrap();
    finish(&mut d);
    assert!(d.visible().is_empty());
    assert_eq!(d.rows[0].projects, ["Campaign"]);
    assert_eq!(fs::read_to_string(&path).unwrap(), EXAMPLE);
    assert!(app.settings.history().is_empty());
    assert!(Catalog::load(&file).unwrap().files.is_empty());
}

#[test]
fn invalid_catalog_and_failed_saves_never_replace_existing_data() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let file = root.join("library.json");
    for invalid in [
        "{",
        r#"{"version":2,"files":[],"favorites":[]}"#,
        r#"{"version":1,"files":["relative.CT"],"favorites":[]}"#,
    ] {
        fs::write(&file, invalid).unwrap();
        let mut d = Dialog::new(&start(root).settings);
        assert!(d.read_error.is_some());
        assert!(d.add(vec![root.join("file.ct")]).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), invalid);
    }
    let mut d = Dialog {
        path: Some(file.join("impossible")),
        ..Default::default()
    };
    assert!(d.add(vec![root.join("file.ct")]).is_err());
    assert!(d.catalog.files.is_empty() && d.rows.is_empty());
}

#[test]
fn library_preview_search_open_and_unsaved_prompt() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("My game.CT");
    fs::write(&file, EXAMPLE).unwrap();
    let mut app = start(dir.path());
    let ctx = egui::Context::default();
    crate::desktop::style(&ctx);
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Libreria");
    let d = app.library.as_mut().unwrap();
    d.add(vec![file.clone()]).unwrap();
    finish(d);
    frame(&ctx, &mut app, vec![]);
    let out = frame(&ctx, &mut app, vec![]);
    for text in [
        "Libreria tabelle",
        "Importa file…",
        "Importa cartella…",
        "Compatibilità",
        "Autonome",
        "Gruppi",
        "Preferite",
        "Duplicati",
        "Chiudi",
    ] {
        assert!(label(&out, text).is_some(), "{text}");
    }
    assert!(app.doc.is_none() && app.settings.history().is_empty());
    shortcut(&ctx, &mut app, Key::F, Modifiers::COMMAND);
    frame(&ctx, &mut app, vec![egui::Event::Text("energy".into())]);
    assert_eq!(app.library.as_ref().unwrap().query, "energy");
    click(&ctx, &mut app, "★  Aggiungi alle preferite");
    click(&ctx, &mut app, "Preferite");
    assert_eq!(app.library.as_ref().unwrap().visible(), [0]);
    click(&ctx, &mut app, "Apri tabella");
    assert!(app.library.is_none() && app.home.is_none());
    assert_eq!(app.doc.as_ref().unwrap().path.as_ref(), Some(&file));
    app.doc.as_mut().unwrap().table.entries[0].description.value = "Keep me".into();
    shortcut(&ctx, &mut app, Key::B, Modifiers::COMMAND);
    finish(app.library.as_mut().unwrap());
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Apri tabella");
    assert!(app.pending.is_some());
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Annulla");
    assert!(app.doc.unwrap().table.changed());
}

#[test]
fn low_index_budget_keeps_full_compatibility_and_marks_partial_results() {
    let mut budget = 0;
    let summary = Summary::analyze(Table::parse(EXAMPLE.to_owned()).unwrap(), &mut budget);
    assert!(summary.partial && summary.terms.is_empty());
    assert_eq!(summary.counts, [1, 2, 0, 0, 2]);
    assert!(summary.matching_entries("energy").next().is_none());
}

#[test]
fn link_from_library_then_remove_import_preserves_project_and_document() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("research.CT");
    fs::write(&file, EXAMPLE).unwrap();
    let mut app = start(dir.path());
    app.change_project(Change::Create("Campaign".into()));
    app.example();
    let ctx = egui::Context::default();
    crate::desktop::style(&ctx);
    let output = frame(&ctx, &mut app, vec![]);
    for text in ["Libreria", "Recenti", "Apri", "Salva copia"] {
        assert!(label(&output, text).is_some(), "{text}");
    }
    click(&ctx, &mut app, "Libreria");
    let d = app.library.as_mut().unwrap();
    d.add(vec![file.clone()]).unwrap();
    finish(d);
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Collega al progetto");
    finish(app.library.as_mut().unwrap());
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Rimuovi dalla libreria");
    let d = app.library.as_mut().unwrap();
    finish(d);
    assert_eq!(d.rows[0].projects, ["Campaign"]);
    assert!(d.catalog.files.is_empty());
    assert!(app.doc.as_ref().unwrap().path.is_none());
    assert!(app.settings.history().is_empty());
    let mut d = Dialog::new(&start(dir.path()).settings);
    finish(&mut d);
    assert_eq!(d.rows[0].path, file);
}

fn wait_for_label(ctx: &egui::Context, app: &mut App, text: &str) {
    let start = Instant::now();
    loop {
        let out = frame(ctx, app, vec![]);
        if label(&out, text).is_some() {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(3), "missing {text}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn comparing_from_library_preserves_unsaved_edits_history_and_source_files() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("A.CT");
    let b = dir.path().join("B.CT");
    let changed = EXAMPLE
        .replace("Energy", "Gold")
        .replace("100", "120")
        .replace("Movement speed", "Boost");
    fs::write(&a, EXAMPLE).unwrap();
    fs::write(&b, &changed).unwrap();
    let mut app = start(dir.path());
    app.open(a.clone());
    app.doc.as_mut().unwrap().table.entries[1].description.value = "Unpublished".into();
    let ctx = egui::Context::default();
    crate::desktop::style(&ctx);
    frame(&ctx, &mut app, vec![]);
    shortcut(&ctx, &mut app, egui::Key::B, egui::Modifiers::COMMAND);
    let library = app.library.as_mut().unwrap();
    library.add(vec![a.clone(), b.clone()]).unwrap();
    finish(library);
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Confronta…");
    wait_for_label(&ctx, &mut app, "Scegli la seconda tabella");
    click(&ctx, &mut app, "B.CT");
    wait_for_label(&ctx, &mut app, "Modificate 2");
    let out = frame(&ctx, &mut app, vec![]);
    for text in [
        "Scambia",
        "Cambia tabella",
        "3 invariate",
        "Indirizzo",
        "Gold",
        "Energy",
    ] {
        assert!(label(&out, text).is_some(), "{text}");
    }
    shortcut(&ctx, &mut app, egui::Key::F, egui::Modifiers::COMMAND);
    let out = frame(&ctx, &mut app, vec![egui::Event::Text("boost".into())]);
    assert!(label(&out, "~  #12  Boost").is_some());
    assert!(label(&out, "~  #11  Gold").is_none());
    click(&ctx, &mut app, "Scambia");
    wait_for_label(&ctx, &mut app, "~  #11  Energy");
    click(&ctx, &mut app, "Torna alla libreria");
    wait_for_label(&ctx, &mut app, "Libreria tabelle");
    click(&ctx, &mut app, "Chiudi");
    assert!(app.library.is_none() && app.pending.is_none());
    assert_eq!(app.settings.history(), std::slice::from_ref(&a));
    let editor = app.doc.unwrap();
    assert!(editor.table.changed());
    assert_eq!(editor.table.entries[1].description.value, "Unpublished");
    assert_eq!(fs::read_to_string(a).unwrap(), EXAMPLE);
    assert_eq!(fs::read_to_string(b).unwrap(), changed);
}
