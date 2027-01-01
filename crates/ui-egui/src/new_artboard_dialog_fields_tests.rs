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

/// OK sends `nestLayers` (#25788): the board, made over the canvas, takes the Background in as "Layer 0".
#[test]
fn ok_moves_the_background_into_the_new_board() {
    let mut app = app();
    let id = open(&mut app);
    passes(&mut app);
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    passes(&mut app);
    let doc = &app.session.active().unwrap().doc;
    assert!(doc.background().is_none(), "the Background left the top level");
    let board = doc.layer(doc.artboards()[0].0).unwrap();
    let inside: Vec<_> = board.children().unwrap().iter().map(|layer| layer.name.as_str()).collect();
    assert_eq!(inside, ["Layer 0"]);
}

/// A board made through the dialog while recording is a step an action file can hold: it records
/// where the board went (the dialog sends a size only), saves, loads in another session and plays to the
/// same board with the same layers in it.
#[test]
fn a_step_recorded_through_the_dialog_saves_loads_and_plays_the_same() {
    let mut app = app();
    app.run("actions.record", json!({"name": "Board"})).unwrap();
    let id = open(&mut app);
    passes(&mut app);
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    passes(&mut app);
    app.run("actions.stop", json!({})).unwrap();
    let made = {
        let doc = &app.session.active().unwrap().doc;
        let (board, _, data) = doc.artboards()[0];
        (data.rect, doc.layer(board).unwrap().children().unwrap().len(), doc.background().is_none())
    };
    assert_eq!(made.1, 1, "the dialog's board took the Background in");
    let saved = app.run("actions.save", json!({"action": "Board"})).expect("the recorded step saves");
    assert_eq!(saved["skipped"], json!([]), "no step is left out");

    let mut other = self::app();
    other.run("actions.load", json!({"data": saved["data"]})).unwrap();
    other.run("actions.play", json!({"action": "Board"})).unwrap();
    let doc = &other.session.active().unwrap().doc;
    let (board, _, data) = doc.artboards()[0];
    assert_eq!((data.rect, doc.layer(board).unwrap().children().unwrap().len(), doc.background().is_none()), made);
}

/// The dialog's own OK nests; a recorded step's editor (a paused action, Record Again) keeps the
/// `nestLayers` the step has, and a step without it makes an empty board as it always did.
#[test]
fn a_recorded_steps_editor_keeps_its_own_nest_layers() {
    let mut fields = craft::ui::patterns::form_dialogs::DialogFields::new();
    fields.set("width", craft::ui::patterns::form_dialogs::FieldValue::Number(100.0));
    assert!(crate::filter_dialog::command_params(COMMAND, &fields).get("nestLayers").is_none());
    for recorded in [json!({"nestLayers": true}), json!({"nestLayers": false})] {
        let mut answer = crate::filter_dialog::command_params(COMMAND, &fields);
        crate::filter_dialog::add_hidden_values(&mut answer, &crate::filter_dialog::hidden_values(COMMAND, &recorded));
        assert_eq!(answer.get("nestLayers"), recorded.get("nestLayers"));
    }
    let mut answer = crate::filter_dialog::command_params(COMMAND, &fields);
    crate::filter_dialog::add_hidden_values(&mut answer, &crate::filter_dialog::hidden_values(COMMAND, &json!({"rect": [0, 0, 10, 10]})));
    assert!(answer.get("nestLayers").is_none(), "{answer}");
}
