//! #13969: Layers to Files refuses an empty or missing destination with an alert and stays open; an unsaved document
//! starts with an empty Destination.
use crate::PhotocraftApp;
use craft::ui::dialog::{DialogId, HostedAlert, StackDialog};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Value, json};

const COMMAND: &str = "file.export.layersToFiles";

fn app() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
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

/// Presses OK and lets the host judge it.
fn press_ok(app: &mut PhotocraftApp, ctx: &egui::Context, dialog: DialogId) {
    let _ = crate::dialogs::confirm(app, ctx, dialog);
    crate::dialogs::params::take(app, ctx);
}

fn is_open(app: &PhotocraftApp, dialog: DialogId) -> bool {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(dialog).is_some()
}

fn field(app: &PhotocraftApp, dialog: DialogId, key: &str) -> Option<Value> {
    serde_json::to_value(app.framework.dialogs.get_by_id::<HostedParamDialog>(dialog)?.fields()).ok()?.get(key).cloned()
}

fn alert_text(app: &PhotocraftApp) -> String {
    app.framework.dialogs.get::<HostedAlert>().and_then(|a| a.json_fields()).map(|f| f.to_string()).unwrap_or_default()
}

#[test]
fn an_unsaved_document_starts_with_an_empty_destination() {
    let (mut app, ctx) = app();
    let dialog = open(&mut app, &ctx);
    assert_eq!(field(&app, dialog, "dir"), Some(json!("")));
}

#[test]
fn a_refused_destination_keeps_the_dialog_open_with_its_values() {
    let (mut app, ctx) = app();
    let parent = tempfile::tempdir().unwrap();
    let missing = parent.path().join("nosuchdir");
    let dialog = open(&mut app, &ctx);
    set(&mut app, &ctx, dialog, "prefix", json!("trial"));
    for (dir, message) in [(json!(""), "Please specify destination."), (json!(missing), "Destination does not exist.")] {
        set(&mut app, &ctx, dialog, "dir", dir.clone());
        press_ok(&mut app, &ctx, dialog);
        assert!(is_open(&app, dialog), "{message}: the dialog stays open");
        assert_eq!(field(&app, dialog, "prefix"), Some(json!("trial")), "{message}: its values are kept");
        assert!(alert_text(&app).contains(message), "{message}: {}", alert_text(&app));
        let _ = app.framework.dialogs.take::<HostedAlert>();
    }
    assert!(!missing.exists(), "no folder is created");
}

#[test]
fn an_existing_destination_exports() {
    let (mut app, ctx) = app();
    let dir = tempfile::tempdir().unwrap();
    let dialog = open(&mut app, &ctx);
    set(&mut app, &ctx, dialog, "dir", json!(dir.path()));
    press_ok(&mut app, &ctx, dialog);
    assert!(!is_open(&app, dialog));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}
