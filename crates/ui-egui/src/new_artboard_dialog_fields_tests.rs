use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::json;

const COMMAND: &str = "layer.new.artboard";

fn app() -> Box<crate::PhotocraftApp> {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 640, "height": 480})).unwrap();
    app
}

fn passes(app: &mut crate::PhotocraftApp) {
    for _ in 0..3 {
        crate::dialogs::testing::show(app);
    }
}

fn open(app: &mut crate::PhotocraftApp) -> craft::ui::dialog::DialogId {
    let (rows, fields) = super::params_for(app, COMMAND).unwrap();
    super::open_form(app, COMMAND, "", rows, fields, serde_json::Value::Null)
}

fn set(app: &mut crate::PhotocraftApp, id: craft::ui::dialog::DialogId, key: &str, value: serde_json::Value) {
    crate::new_layer_ui::testing::set(app, id, key, value).unwrap();
    passes(app);
}

#[test]
fn mounted_new_artboard_preset_confirmation_and_reopen_use_fresh_defaults() {
    let mut app = app();
    let id = open(&mut app);
    passes(&mut app);
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields();
    assert_eq!(fields.text("name"), Some("Artboard 1"));
    assert_eq!((fields.int("width"), fields.int("height")), (Some(640), Some(480)));
    assert_eq!(fields.text("preset"), Some(""));

    set(&mut app, id, "preset", json!("Web 1280"));
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields();
    assert_eq!((fields.int("width"), fields.int("height")), (Some(1280), Some(800)));
    set(&mut app, id, "width", json!(900));
    assert_eq!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().text("preset"), Some(""));

    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    passes(&mut app);
    let boards = app.session.active().unwrap().doc.artboards();
    assert_eq!(boards.len(), 1);
    assert_eq!(boards[0].1, "Artboard 1");
    assert_eq!((boards[0].2.rect.width(), boards[0].2.rect.height()), (900, 800));
    assert_eq!(boards[0].2.preset, "");

    let reopened = open(&mut app);
    passes(&mut app);
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(reopened).unwrap().fields();
    assert_eq!(fields.text("preset"), Some(""));
    assert_eq!(fields.text("name"), Some("Artboard 2"));
    assert_eq!((fields.int("width"), fields.int("height")), (Some(900), Some(800)));
    crate::dialogs::cancel(&mut app, &ctx, reopened).unwrap();
    assert_eq!(app.session.active().unwrap().doc.artboards().len(), 1);
}

#[test]
fn new_artboard_command_empty_or_omitted_name_uses_the_dialog_name_rule() {
    let mut app = app();
    app.run(COMMAND, json!({"name": ""})).unwrap();
    app.run(COMMAND, json!({})).unwrap();
    let names: Vec<_> = app.session.active().unwrap().doc.artboards().into_iter().map(|board| board.1.to_owned()).collect();
    assert_eq!(names, ["Artboard 1", "Artboard 2"]);
}

#[test]
fn preset_derivation_updates_the_values_seen_by_automation_confirmation() {
    let mut fields = craft::ui::patterns::form_dialogs::DialogFields::new();
    fields.set("preset", craft::ui::patterns::form_dialogs::FieldValue::Text("Web 1280".into()));
    fields.set("width", craft::ui::patterns::form_dialogs::FieldValue::Number(640.0));
    fields.set("height", craft::ui::patterns::form_dialogs::FieldValue::Number(480.0));
    super::derive(COMMAND, &mut fields);
    assert_eq!((fields.int("width"), fields.int("height")), (Some(1280), Some(800)));
}

#[test]
fn confirming_new_artboard_dialog_with_untouched_name_omits_it_for_action_playback() {
    let mut app = app();
    let ctx = app.ctx().clone();
    app.run("actions.record", json!({"name": "Dialog boards"})).unwrap();
    let id = open(&mut app);
    passes(&mut app);
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    passes(&mut app);
    app.run("actions.stop", json!({})).unwrap();

    let action = app.run("actions.get", json!({"action": "Dialog boards"})).unwrap();
    assert!(action["steps"][0][1].get("name").is_none(), "untouched dialog suggestion must not be recorded: {action}");

    app.run("history.undo", json!({})).unwrap();
    app.run("actions.play", json!({"action": "Dialog boards"})).unwrap();
    app.run("actions.play", json!({"action": "Dialog boards"})).unwrap();
    let names: Vec<_> = app.session.active().unwrap().doc.artboards().into_iter().map(|board| board.1.to_owned()).collect();
    assert_eq!(names, ["Artboard 1", "Artboard 2"]);
}

#[test]
fn confirming_new_artboard_dialog_with_custom_name_keeps_it_in_the_action() {
    let mut app = app();
    let ctx = app.ctx().clone();
    app.run("actions.record", json!({"name": "Named dialog board"})).unwrap();
    let id = open(&mut app);
    passes(&mut app);
    set(&mut app, id, "name", json!("Cover"));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    passes(&mut app);
    app.run("actions.stop", json!({})).unwrap();

    let action = app.run("actions.get", json!({"action": "Named dialog board"})).unwrap();
    assert_eq!(action["steps"][0][1]["name"], "Cover");
}
