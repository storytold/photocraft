//! #13976: Layers to Files reopens with the file type and options of the last run, for any document; Destination and File
//! Name Prefix start from the document each time; Cancel keeps the last run's values.
use crate::PhotocraftApp;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Value, json};

const COMMAND: &str = "file.export.layersToFiles";

fn app() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16, "name": "first"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    (app, ctx)
}

fn open(app: &mut PhotocraftApp, ctx: &egui::Context) -> DialogId {
    let reply = crate::menus::invoke(app, ctx, COMMAND, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let dialog = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    // A hosted form loads its remembered values on its first pass.
    crate::dialogs::params::take(app, ctx);
    dialog
}

fn set(app: &mut PhotocraftApp, ctx: &egui::Context, dialog: DialogId, key: &str, value: Value) {
    app.framework.dialogs.set_json_field(ctx, dialog, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
}

fn field(app: &PhotocraftApp, dialog: DialogId, key: &str) -> Option<Value> {
    serde_json::to_value(app.framework.dialogs.get_by_id::<HostedParamDialog>(dialog)?.fields()).ok()?.get(key).cloned()
}

/// Runs the export once with a JPEG, Visible Layers Only off and Trim on.
fn first_run(app: &mut PhotocraftApp, ctx: &egui::Context, dir: &std::path::Path) {
    let dialog = open(app, ctx);
    set(app, ctx, dialog, "dir", json!(dir));
    set(app, ctx, dialog, "prefix", json!("mine"));
    set(app, ctx, dialog, "format", json!("jpg"));
    set(app, ctx, dialog, "visibleOnly", json!(false));
    set(app, ctx, dialog, "trim", json!(true));
    set(app, ctx, dialog, "quality", json!(4));
    crate::dialogs::confirm(app, ctx, dialog).unwrap();
    crate::dialogs::params::take(app, ctx);
}

#[test]
fn the_next_open_shows_the_last_runs_type_and_options_also_for_another_document() {
    let (mut app, ctx) = app();
    let dir = tempfile::tempdir().unwrap();
    first_run(&mut app, &ctx, dir.path());
    app.run("file.new", json!({"width": 8, "height": 8, "name": "second"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    let dialog = open(&mut app, &ctx);
    assert_eq!(field(&app, dialog, "format"), Some(json!("jpg")));
    assert_eq!(field(&app, dialog, "visibleOnly"), Some(json!(false)));
    assert_eq!(field(&app, dialog, "trim"), Some(json!(true)));
    assert_eq!(field(&app, dialog, "quality").and_then(|v| v.as_f64()), Some(4.0));
}

#[test]
fn destination_and_prefix_start_from_the_document_each_time() {
    let (mut app, ctx) = app();
    let dir = tempfile::tempdir().unwrap();
    first_run(&mut app, &ctx, dir.path());
    app.run("file.new", json!({"width": 8, "height": 8, "name": "second"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    let dialog = open(&mut app, &ctx);
    assert_eq!(field(&app, dialog, "prefix"), Some(json!("second")));
    assert_ne!(field(&app, dialog, "dir"), Some(json!(dir.path())));
}

#[test]
fn cancel_keeps_the_values_of_the_last_run() {
    let (mut app, ctx) = app();
    let dir = tempfile::tempdir().unwrap();
    first_run(&mut app, &ctx, dir.path());
    let dialog = open(&mut app, &ctx);
    // The quality is kept apart from the dialog's memory, so it needs its own check.
    set(&mut app, &ctx, dialog, "quality", json!(9));
    set(&mut app, &ctx, dialog, "format", json!("psd"));
    set(&mut app, &ctx, dialog, "visibleOnly", json!(true));
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    crate::dialogs::params::take(&mut app, &ctx);
    let dialog = open(&mut app, &ctx);
    assert_eq!(field(&app, dialog, "format"), Some(json!("jpg")));
    assert_eq!(field(&app, dialog, "visibleOnly"), Some(json!(false)));
    assert_eq!(field(&app, dialog, "quality").and_then(|v| v.as_f64()), Some(4.0));
}

/// The remembered quality seeds the dialog once. Unticking Custom must stay unticked on the following frames instead of
/// the row's default ticking it again.
#[test]
fn custom_stays_off_after_it_is_cleared_on_a_reopened_dialog() {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let (app, _) = app();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.state_mut().session.edit_prefs(|prefs| {
        prefs.dialogs.insert(COMMAND.into(), json!({"quality": 7}));
    });
    let ctx = h.ctx.clone();
    let dialog = open(h.state_mut(), &ctx);
    set(h.state_mut(), &ctx, dialog, "format", json!("jpg"));
    h.run_steps(4);
    assert_eq!(field(h.state(), dialog, "quality").and_then(|v| v.as_f64()), Some(7.0), "reopened with the remembered quality");

    fn custom<S>(h: &Harness<'_, S>) -> Option<Toggled> {
        h.get_all_by_role_and_label(Role::CheckBox, "Custom").next().unwrap().accesskit_node().toggled()
    }
    assert_eq!(custom(&h), Some(Toggled::True), "Custom is ticked with a remembered quality");
    h.get_all_by_role_and_label(Role::CheckBox, "Custom").next().unwrap().click();
    h.run_steps(4);
    assert_eq!(field(h.state(), dialog, "quality"), None, "clearing Custom leaves no quality");
    assert_eq!(custom(&h), Some(Toggled::False), "Custom stays off on the frames after");
}
