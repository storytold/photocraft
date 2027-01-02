//! #30739: Select › Load Selection opens with fresh values every time: the first channel, Invert off and New
//! Selection, whatever the last OK chose, in this document or another. Other dialogs keep remembering.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const LOAD: &str = "select.loadSelection";

fn new_doc(app: &mut PhotocraftApp, channels: &[&str]) {
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10})).unwrap();
    for c in channels {
        app.run("select.saveSelection", json!({"name": c})).unwrap();
    }
    // The selection stays: without one the combining operations are greyed (#30740).
}

fn passes(app: &mut PhotocraftApp, n: usize) {
    let ctx = app.ctx().clone();
    for _ in 0..n {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

fn top(app: &PhotocraftApp) -> DialogId {
    *app.framework.dialogs.stack().ids().collect::<Vec<_>>().last().expect("an open dialog")
}

fn open(app: &mut PhotocraftApp, command: &str) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, command, json!({})).unwrap();
    passes(app, 3);
    top(app)
}

fn field(app: &PhotocraftApp, id: DialogId, key: &str) -> Value {
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    serde_json::to_value(fields).unwrap().get(key).cloned().unwrap_or(Value::Null)
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    passes(app, 1);
}

fn ok(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    let _ = crate::dialogs::confirm(app, &ctx, id);
    passes(app, 3);
}

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

#[test]
fn the_next_opening_starts_from_the_defaults() {
    let mut app = app();
    new_doc(&mut app, &["Alpha 1", "Alpha 2"]);
    let id = open(&mut app, LOAD);
    let (channel, invert, operation) = (field(&app, id, "channel"), field(&app, id, "invert"), field(&app, id, "operation"));
    assert_eq!(channel, json!("Alpha 1"), "the first entry on the first opening");
    assert_eq!((invert, operation), (json!(false), json!("new")));

    set(&mut app, id, "channel", json!("Alpha 2"));
    set(&mut app, id, "invert", json!(true));
    set(&mut app, id, "operation", json!("subtract"));
    ok(&mut app, id);

    let again = open(&mut app, LOAD);
    assert_eq!(field(&app, again, "channel"), json!("Alpha 1"), "the first entry again");
    assert_eq!(field(&app, again, "invert"), json!(false));
    assert_eq!(field(&app, again, "operation"), json!("new"));
}

#[test]
fn the_same_in_another_document() {
    let mut app = app();
    new_doc(&mut app, &["Alpha 1", "Alpha 2"]);
    let id = open(&mut app, LOAD);
    set(&mut app, id, "channel", json!("transparency"));
    set(&mut app, id, "invert", json!(true));
    set(&mut app, id, "operation", json!("intersect"));
    ok(&mut app, id);

    new_doc(&mut app, &["Beta"]);
    let other = open(&mut app, LOAD);
    assert_eq!(field(&app, other, "channel"), json!("Beta"), "the first entry; a chosen Transparency does not come back");
    assert_eq!(field(&app, other, "invert"), json!(false));
    assert_eq!(field(&app, other, "operation"), json!("new"));
}

/// Other dialogs keep what they remember today: Apply Image's Invert comes back as it was left.
#[test]
fn apply_image_keeps_remembering_its_invert() {
    let mut app = app();
    new_doc(&mut app, &["Alpha 1"]);
    let id = open(&mut app, "image.applyImage");
    assert_eq!(field(&app, id, "sourceInvert"), json!(false));
    set(&mut app, id, "sourceInvert", json!(true));
    ok(&mut app, id);
    let again = open(&mut app, "image.applyImage");
    assert_eq!(field(&app, again, "sourceInvert"), json!(true));
}
