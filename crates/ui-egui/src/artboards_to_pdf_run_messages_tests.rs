//! #13657: Artboards to PDF refuses a destination that does not exist with an alert and stays open, and says when a
//! run finished, with the destination on a second line.
use crate::PhotocraftApp;
use craft::ui::dialog::{DialogId, HostedAlert, StackDialog};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Value, json};

const COMMAND: &str = "file.export.artboardsToPdf";

fn app() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 32})).unwrap();
    app.run("layer.new.artboard", json!({"rect": [0, 0, 32, 32], "name": "Red Board"})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    (app, ctx)
}

fn open(app: &mut PhotocraftApp, ctx: &egui::Context) -> DialogId {
    let reply = crate::menus::invoke(app, ctx, COMMAND, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap()
}

fn set(app: &mut PhotocraftApp, ctx: &egui::Context, dialog: DialogId, key: &str, value: Value) {
    app.framework.dialogs.set_json_field(ctx, dialog, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
}

/// Presses Run and lets the host judge it.
fn press_run(app: &mut PhotocraftApp, ctx: &egui::Context, dialog: DialogId) {
    let _ = crate::dialogs::confirm(app, ctx, dialog);
    crate::dialogs::params::take(app, ctx);
}

fn is_open(app: &PhotocraftApp, dialog: DialogId) -> bool {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(dialog).is_some()
}

fn field(app: &PhotocraftApp, dialog: DialogId, key: &str) -> Option<Value> {
    serde_json::to_value(app.framework.dialogs.get_by_id::<HostedParamDialog>(dialog)?.fields()).ok()?.get(key).cloned()
}

fn alert_message(app: &PhotocraftApp) -> String {
    let fields = app.framework.dialogs.get::<HostedAlert>().and_then(|a| a.json_fields());
    fields.and_then(|f| f.get("message").and_then(Value::as_str).map(str::to_owned)).unwrap_or_default()
}

#[test]
fn a_missing_destination_keeps_the_dialog_open_with_its_values() {
    let (mut app, ctx) = app();
    let parent = tempfile::tempdir().unwrap();
    let missing = parent.path().join("nodir");
    let dialog = open(&mut app, &ctx);
    set(&mut app, &ctx, dialog, "prefix", json!("trial"));
    set(&mut app, &ctx, dialog, "dir", json!(missing));
    press_run(&mut app, &ctx, dialog);
    assert!(is_open(&app, dialog), "the dialog stays open");
    assert_eq!(field(&app, dialog, "prefix"), Some(json!("trial")), "its values are kept");
    assert!(alert_message(&app).contains("Destination does not exist."), "{}", alert_message(&app));
    assert!(!missing.exists(), "no folder is created");
}

#[test]
fn a_finished_run_says_so_with_the_destination_on_a_second_line() {
    let (mut app, ctx) = app();
    let dir = tempfile::tempdir().unwrap();
    let dialog = open(&mut app, &ctx);
    set(&mut app, &ctx, dialog, "dir", json!(dir.path()));
    press_run(&mut app, &ctx, dialog);
    assert!(!is_open(&app, dialog));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "the PDF is written");
    let message = alert_message(&app);
    let lines: Vec<&str> = message.lines().collect();
    assert_eq!(lines.first(), Some(&"Artboards To PDF was successful."), "{message}");
    assert_eq!(lines.get(1), Some(&dir.path().to_string_lossy().as_ref()), "{message}");
    assert_eq!(lines.len(), 2, "no note about a profile the document never had: {message}");
}

#[test]
fn a_finished_run_only_notes_an_omitted_profile_when_it_was_requested() {
    for include in [true, false] {
        let (mut app, ctx) = app();
        app.run("image.mode.cmyk", json!({})).unwrap();
        let cmyk = craft::cms::Builtin::CoatedCmyk.profile().to_bytes();
        std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).icc_profile = Some(cmyk);
        let dir = tempfile::tempdir().unwrap();
        let dialog = open(&mut app, &ctx);
        set(&mut app, &ctx, dialog, "dir", json!(dir.path()));
        set(&mut app, &ctx, dialog, "includeIcc", json!(include));
        press_run(&mut app, &ctx, dialog);
        assert!(!is_open(&app, dialog));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        let message = alert_message(&app);
        assert_eq!(message.lines().nth(2), include.then_some("The document's ICC profile could not be embedded in the PDF."), "{message}");
    }
}

/// Off Windows a Destination ending in a backslash is part of each file name, so the dialog checks the folder the
/// files go to, as the engine does, and runs.
#[cfg(unix)]
#[test]
fn a_trailing_backslash_destination_is_checked_by_the_folder_the_files_go_to() {
    let (mut app, ctx) = app();
    let parent = tempfile::tempdir().unwrap();
    let dialog = open(&mut app, &ctx);
    set(&mut app, &ctx, dialog, "mode", json!("perArtboard"));
    set(&mut app, &ctx, dialog, "dir", json!(format!("{}/out\\", parent.path().display())));
    press_run(&mut app, &ctx, dialog);
    assert!(!is_open(&app, dialog), "{}", alert_message(&app));
    assert!(std::fs::read_dir(parent.path()).unwrap().count() > 0, "the files are written");
}

#[test]
fn float_rgb_only_warns_when_a_requested_profile_cannot_describe_linear_samples() {
    use craft::cms::Builtin;
    use std::sync::Arc;

    for (profile, include, warn) in [(Builtin::Srgb, true, true), (Builtin::Srgb, false, false), (Builtin::LinearSrgb, true, false)] {
        let (mut app, ctx) = app();
        app.run("file.new", json!({"width":64,"height":32,"depth":32})).unwrap();
        app.run("layer.new.artboard", json!({"rect":[0,0,32,32],"name":"Float Board"})).unwrap();
        Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).icc_profile = Some(profile.profile().to_bytes());
        let dir = tempfile::tempdir().unwrap();
        let dialog = open(&mut app, &ctx);
        set(&mut app, &ctx, dialog, "dir", json!(dir.path()));
        set(&mut app, &ctx, dialog, "includeIcc", json!(include));
        press_run(&mut app, &ctx, dialog);
        assert!(!is_open(&app, dialog));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        let message = alert_message(&app);
        assert_eq!(message.lines().nth(2), warn.then_some("The document's ICC profile could not be embedded in the PDF."), "{message}");
    }
}
