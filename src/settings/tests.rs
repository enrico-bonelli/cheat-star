use super::*;
use crate::desktop::tests::{click, frame, label};
use std::os::unix::fs::PermissionsExt;
use tempfile::tempdir;

fn start(path: &Path) -> App {
    App::from_settings(Settings::from_path(
        Some(path.to_owned()),
        Language::Italian,
    ))
}

#[test]
fn config_location_and_invalid_files_are_safe() {
    let home = Some(PathBuf::from("/home/player"));
    assert_eq!(
        config_path(Some("/custom".into()), home.clone()).unwrap(),
        Path::new("/custom/cheat-star/settings.json")
    );
    assert_eq!(
        config_path(Some("relative".into()), home).unwrap(),
        Path::new("/home/player/.config/cheat-star/settings.json")
    );
    assert!(config_path(None, None).is_none());
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, "{").unwrap();
    let app = start(&path);
    assert!(app.settings.warning.is_some());
    assert_eq!(app.scanner.limit_mib, Some(512));
    assert!(app.doc.is_none());
    fs::write(&path,r#"{"layout":{"size":[-1,0],"panels":{"fraction":5,"tools_width":-7}},"recent":["relative.CT","/tmp/demo.ct","/tmp/demo.ct"],"limit_mib":9000}"#).unwrap();
    let app = start(&path);
    assert!(app.settings.warning.is_none());
    assert_eq!(app.settings.prefs.layout.size, MIN_SIZE);
    assert_eq!(app.scanner.limit_mib, Some(4096));
    assert_eq!(app.settings.prefs.recent, [PathBuf::from("/tmp/demo.ct")]);
}

#[test]
fn lua_timeout_defaults_validates_and_round_trips() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    for (json, value) in [
        ("{}", 5),
        (r#"{"lua_timeout_secs":0}"#, 5),
        (r#"{"lua_timeout_secs":61}"#, 5),
        (r#"{"lua_timeout_secs":1}"#, 1),
        (r#"{"lua_timeout_secs":60}"#, 60),
    ] {
        fs::write(&path, json).unwrap();
        assert_eq!(
            start(&path).settings.lua_timeout().duration(),
            Duration::from_secs(value)
        );
    }
    let mut app = start(&path);
    app.settings.prefs.lua_timeout_secs = LuaTimeout(12);
    app.settings.flush();
    assert_eq!(
        start(&path).settings.lua_timeout().duration(),
        Duration::from_secs(12)
    );
}

#[test]
fn recent_tables_are_bounded_and_only_successful_opens_are_recorded() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("config/settings.json");
    let mut app = start(&path);
    for n in 0..12 {
        let ct = dir.path().join(format!("{n}.ct"));
        fs::write(&ct, crate::desktop::EXAMPLE).unwrap();
        app.open(ct);
    }
    let newest = dir.path().join("5.ct");
    app.open(newest.clone());
    app.open(dir.path().join("missing.ct"));
    assert_eq!(app.settings.prefs.recent.len(), 10);
    assert_eq!(app.settings.prefs.recent[0], newest);
    assert!(app.error.is_some());
    app.settings.flush();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let fresh = start(&path);
    assert_eq!(fresh.settings.prefs.recent, app.settings.prefs.recent);
    assert!(fresh.doc.is_none() && fresh.scanner.session.is_none());
    let json = fs::read_to_string(&path).unwrap();
    assert!(!json.contains("demo") && !json.contains("Movement speed"));
}

#[test]
fn italian_ui_switches_language_and_restores_layout() {
    let ctx = Context::default();
    crate::desktop::style(&ctx);
    let dir = tempdir().unwrap();
    let path = dir.path().join("config/settings.json");
    let mut app = start(&path);
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Area di lavoro");
    let out = frame(&ctx, &mut app, vec![]);
    for name in [
        "Recenti",
        "Apri",
        "Prima scansione",
        "Successiva",
        "Nuovo gruppo",
        "Aggiungi",
        "Processo",
    ] {
        assert!(label(&out, name).is_some(), "missing {name}");
    }
    click(&ctx, &mut app, "Esplora l’esempio");
    let out = frame(&ctx, &mut app, vec![]);
    for name in [
        "Organizza",
        "Salva copia",
        "Dettagli",
        "Compatibilità",
        "Comprimi tutto",
        "Aggiungi",
    ] {
        assert!(label(&out, name).is_some(), "missing {name}");
    }
    crate::desktop::tests::shortcut(&ctx, &mut app, egui::Key::F, egui::Modifiers::COMMAND);
    let out = frame(&ctx, &mut app, vec![egui::Event::Text("demo".into())]);
    for text in ["1/2", "↑", "↓", "×"] {
        assert!(label(&out, text).is_some(), "missing {text}");
    }
    click(&ctx, &mut app, "↓");
    assert_eq!(app.doc.as_ref().unwrap().selected, Some(2));
    click(&ctx, &mut app, "×");
    click(&ctx, &mut app, "Compatibilità");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Esterne 2");
    click(&ctx, &mut app, "#12  Movement speed");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Tipo e puntatore");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Annulla");
    assert_eq!(
        app.doc.as_ref().unwrap().table.to_xml().unwrap(),
        crate::desktop::EXAMPLE
    );
    click(&ctx, &mut app, "Scanner");
    app.scanner.limit_mib = Some(768);
    app.workspace = serde_json::from_str(r#"{"fraction":0.65,"tools_width":475}"#).unwrap();
    click(&ctx, &mut app, "⚙");
    frame(&ctx, &mut app, vec![]);
    let output = frame(&ctx, &mut app, vec![]);
    assert!(label(&output, "Tempo limite Lua").is_some());
    app.settings.prefs.lua_timeout_secs = LuaTimeout(12);
    click(&ctx, &mut app, "Predefinito");
    assert_eq!(
        app.settings.lua_timeout().duration(),
        Duration::from_secs(5)
    );
    click(&ctx, &mut app, "English");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Done");
    let mut fresh = start(&path);
    assert!(fresh.scanner.hidden && fresh.workspace == app.workspace);
    assert_eq!(fresh.scanner.limit_mib, Some(768));
    assert_eq!(fresh.settings.prefs.layout.size, MIN_SIZE);
    let output = frame(&ctx, &mut fresh, vec![]);
    assert!(label(&output, "Open a table").is_some());
    click(&ctx, &mut fresh, "⚙");
    frame(&ctx, &mut fresh, vec![]);
    click(&ctx, &mut fresh, "Reset layout");
    click(&ctx, &mut fresh, "Done");
    assert!(!fresh.scanner.hidden && fresh.workspace == Workspace::default());
}

#[test]
fn opening_recent_keeps_discard_prompt_and_history_can_be_disabled() {
    let ctx = Context::default();
    crate::desktop::style(&ctx);
    let dir = tempdir().unwrap();
    let path = dir.path().join("preferences.json");
    let mut app = start(&path);
    let file = dir.path().join("pròva.CT");
    fs::write(&file, crate::desktop::EXAMPLE).unwrap();
    app.open(file.clone());
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Nuova");
    click(&ctx, &mut app, "Organizza");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Nuovo gruppo");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Recenti");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "pròva.CT");
    frame(&ctx, &mut app, vec![]);
    assert!(app.pending.is_some());
    click(&ctx, &mut app, "Annulla");
    assert!(app.doc.as_ref().unwrap().table.changed());
    click(&ctx, &mut app, "Recenti");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "pròva.CT");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Scarta modifiche");
    assert_eq!(app.doc.as_ref().unwrap().path.as_ref(), Some(&file));
    click(&ctx, &mut app, "⚙");
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Ricorda le tabelle recenti");
    click(&ctx, &mut app, "Fine");
    let mut fresh = start(&path);
    fresh.open(file);
    assert!(!fresh.settings.prefs.remember_recent);
    assert!(fresh.settings.prefs.recent.is_empty());
}
#[test]
fn recent_copies_preserve_linux_paths_and_ignore_failed_saves() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    let dir = tempdir().unwrap();
    let config = dir.path().join("settings.json");
    let mut app = start(&config);
    let source = dir.path().join("first.CT");
    fs::write(&source, crate::desktop::EXAMPLE).unwrap();
    app.open(source.clone());
    let target = dir
        .path()
        .join(OsString::from_vec(vec![255, b'.', b'C', b'T']));
    app.save_to(target.clone());
    app.save_to(source.clone());
    assert!(app.error.is_some());
    app.settings.flush();
    assert_eq!(start(&config).settings.prefs.recent, [target, source]);
}

#[test]
fn position_is_restored_within_the_screen_and_maximization_keeps_normal_size() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(
        &path,
        r#"{"layout":{"position":[2000,-10],"size":[990,670]}}"#,
    )
    .unwrap();
    let ctx = Context::default();
    let mut app = start(&path);
    let mut input = egui::RawInput::default();
    let size = vec2(990., 670.);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    input.screen_rect = Some(rect);
    let info = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    info.outer_rect = Some(rect);
    info.monitor_size = Some(vec2(1200., 900.));
    let mut out = ctx.run_ui(input.clone(), |ui| app.draw(ui));
    out.textures_delta.clear();
    let root = &out.viewport_output[&egui::ViewportId::ROOT];
    assert!(
        root.commands.iter().any(
            |cmd| matches!(cmd,ViewportCommand::OuterPosition(pos) if *pos==egui::pos2(210.,0.))
        )
    );
    input.screen_rect = Some(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        vec2(1200., 900.),
    ));
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .maximized = Some(true);
    ctx.run_ui(input, |ui| app.draw(ui)).textures_delta.clear();
    app.settings.flush();
    let saved = Preferences::read(&path).unwrap();
    assert_eq!(saved.layout.size, [990., 670.]);
    assert!(saved.layout.maximized);
}

#[test]
fn shortcut_and_layout_opt_out_keep_defaults_after_restart() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    let mut app = start(&path);
    let ctx = Context::default();
    crate::desktop::style(&ctx);
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, "Area di lavoro");
    click(&ctx, &mut app, "Scanner");
    crate::desktop::tests::shortcut(&ctx, &mut app, egui::Key::Comma, egui::Modifiers::COMMAND);
    click(
        &ctx,
        &mut app,
        "Ricorda dimensioni e disposizione dei pannelli",
    );
    click(&ctx, &mut app, "Fine");
    let fresh = start(&path);
    assert!(app.scanner.hidden && !fresh.scanner.hidden);
    assert!(!fresh.settings.prefs.restore_layout);
    assert_eq!(fresh.settings.prefs.layout.size, SIZE);
}

#[test]
fn language_follows_the_system_until_one_is_chosen() {
    let system = |vars: &[(&str, &str)]| {
        system_language(|name| {
            let found = vars.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| (*value).to_owned())
        })
    };
    for italian in [
        &[("LANG", "it_IT.UTF-8")][..],
        &[("LANG", "it_CH.UTF-8"), ("LANGUAGE", "")],
        &[("LANG", "en_US.UTF-8"), ("LC_ALL", "it_IT@euro")],
        &[("LANG", "en_US.UTF-8"), ("LC_MESSAGES", "it")],
        &[("LANG", "de_DE.UTF-8"), ("LANGUAGE", "de:it:en")],
    ] {
        assert!(system(italian) == Language::Italian, "{italian:?}");
    }
    for english in [
        &[][..],
        &[("LANG", "C.UTF-8"), ("LANGUAGE", "it")],
        &[("LANG", "en_GB.UTF-8")],
        &[("LANG", "fr_FR.UTF-8")],
        &[("LANG", "it_IT.UTF-8"), ("LANGUAGE", "en_US:it")],
        &[("LANG", "it_IT.UTF-8"), ("LC_ALL", "POSIX")],
    ] {
        assert!(system(english) == Language::English, "{english:?}");
    }

    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let read = |system| Settings::from_path(Some(path.clone()), system);
    assert!(read(Language::English).language() == Language::English);
    // Files of earlier versions name Italian even if nobody chose it.
    fs::write(&path, r#"{"language":"italian"}"#).unwrap();
    assert!(read(Language::English).language() == Language::English);
    assert!(read(Language::Italian).language() == Language::Italian);
    fs::write(&path, r#"{"language":"english"}"#).unwrap();
    assert!(read(Language::Italian).language() == Language::English);
    let mut settings = read(Language::English);
    settings.prefs.ui_language = Some(Language::Italian);
    settings.flush();
    assert!(read(Language::English).language() == Language::Italian);
}
