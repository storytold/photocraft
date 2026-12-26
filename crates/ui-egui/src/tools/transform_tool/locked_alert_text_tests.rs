//! #25352: Edit > Transform > Skew, Distort and Perspective refused for a locked layer among several selected ones say
//! "Could not transform because the layer is locked."; Free Transform keeps its own text, and so do Scale and Rotate
//! unless the Background is the locked layer (#28316).

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::menus::invoke;

const TRANSFORM_LOCKED: &str = "Could not transform because the layer is locked.";
const FREE_TRANSFORM_LOCKED: &str = "Could not complete the Free Transform command because the layer is locked.";

/// A 200 x 200 document with the Background and a layer A both selected.
fn background_and_a() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.session.execute("shape.create", json!({"kind": "rect", "rect": [20, 30, 40, 40], "fill": "#ff0000"})).unwrap();
    let bg = app.session.active().unwrap().doc.layers[0].id;
    app.session.execute("layer.select", json!({"layer": bg.0, "mode": "add"})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    (app, ctx)
}

/// A 200 x 200 document with a layer A and a position-locked layer B both selected.
fn a_and_locked_b() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.session.execute("shape.create", json!({"kind": "rect", "rect": [20, 30, 40, 40], "fill": "#ff0000"})).unwrap();
    app.session.execute("shape.create", json!({"kind": "rect", "rect": [100, 100, 40, 40], "fill": "#0000ff"})).unwrap();
    let (a, b) = {
        let doc = &app.session.active().unwrap().doc;
        (doc.layers[1].id, doc.layers[2].id)
    };
    app.session.execute("layer.setProps", json!({"layer": b.0, "locks": {"position": true}})).unwrap();
    app.session.execute("layer.select", json!({"layer": a.0, "mode": "add"})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    (app, ctx)
}

type Setup = fn() -> (Box<PhotocraftApp>, egui::Context);

fn alert_messages(app: &PhotocraftApp) -> Vec<String> {
    app.framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .filter(|d| d.key.as_deref() == Some("alert"))
        .filter_map(|d| d.fields.as_ref()?.get("message").and_then(Value::as_str).map(str::to_string))
        .collect()
}

fn refused_with(setup: Setup, id: &str) -> Vec<String> {
    let (mut app, ctx) = setup();
    let before = app.session.active().unwrap().doc.clone();
    let refusal = invoke(&mut app, &ctx, id, json!({})).expect_err(id);
    assert!(app.ui.transform.is_none(), "{id}: no box opens");
    assert!(app.session.active().unwrap().doc == before, "{id}: nothing changed");
    // An automation caller reads the text the alert shows.
    assert_eq!(alert_messages(&app), [refusal.clone()], "{id}");
    vec![refusal]
}

#[test]
fn skew_distort_and_perspective_say_could_not_transform() {
    for (setup, id) in
        [(background_and_a as Setup, "edit.transform.skew"), (a_and_locked_b, "edit.transform.distort"), (a_and_locked_b, "edit.transform.perspective")]
    {
        assert_eq!(refused_with(setup, id), [TRANSFORM_LOCKED], "{id}");
    }
}

#[test]
fn scale_and_rotate_change_their_text_for_the_background_and_free_transform_does_not() {
    for id in ["edit.transform.scale", "edit.transform.rotate"] {
        assert_eq!(refused_with(background_and_a, id), [TRANSFORM_LOCKED], "{id}");
    }
    for id in ["edit.transform.scale", "edit.transform.rotate", "edit.freeTransform"] {
        assert_eq!(refused_with(a_and_locked_b, id), [FREE_TRANSFORM_LOCKED], "{id}");
    }
    assert_eq!(refused_with(background_and_a, "edit.freeTransform"), [FREE_TRANSFORM_LOCKED]);
}
