//! #12850: when the History Brush can't paint a layer's pixels, a press opens the reference
//! application's alert with OK and paints nothing. The alert is listed in `ui.inspect` and closed
//! by `ui.dialog.confirm`; `paint.historyBrush` returns the same text.

use photocraft_engine::hidden_target::HISTORY_BRUSH_HIDDEN;
use photocraft_engine::retouch_cmds::{
    HISTORY_BRUSH_CANVAS_SIZE, HISTORY_BRUSH_GROUP, HISTORY_BRUSH_LACKS_LAYER, HISTORY_BRUSH_LOCKED, HISTORY_BRUSH_NO_SOURCE,
};
use serde_json::{Value, json};

use crate::control::{ControlRequest, Reply, handle};
use crate::tools::brush_refusal::brush_refusal_alert_tests::{active, alerts, app, steps, stroke};
use crate::{PhotocraftApp, Tool};

/// A press opens `expected` once, adds no history state, is listed in `ui.inspect`, and OK closes it.
fn assert_alert(app: &mut PhotocraftApp, expected: &str) {
    let before = steps(app);
    stroke(app);
    assert_eq!(alerts(app), [expected], "the alert, once");
    assert!(!app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);
    assert_eq!(steps(app), before, "nothing painted, no History step");

    let ctx = app.ctx().clone();
    let mut call = |method: &str, params: Value| {
        let (request, _reply) = ControlRequest::new(method, params);
        let Reply::Done(result) = handle(app, &ctx, &request) else { panic!("{method}: expected immediate reply") };
        result
    };
    let inspect = call("ui.inspect", json!({}));
    let dialog = &inspect["result"]["dialogs"][0];
    assert_eq!(dialog["fields"]["message"], expected);
    assert_eq!(call("ui.dialog.confirm", json!({"dialog": dialog["id"]}))["ok"], true);
    assert!(alerts(app).is_empty(), "OK closes the alert");
}

/// The command refuses with the same text, and adds no history state.
fn refused_by_command(app: &mut PhotocraftApp, expected: &str) {
    let before = steps(app);
    let e = app.session.execute("paint.historyBrush", json!({"points": [[20, 32]], "size": 12, "hardness": 100})).unwrap_err().to_string();
    assert!(e.contains(expected), "{e}");
    assert_eq!(steps(app), before, "the command adds no History step");
}

#[test]
fn a_hidden_target_layer() {
    let mut app = app(Tool::HistoryBrush);
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    assert_alert(&mut app, HISTORY_BRUSH_HIDDEN);
    refused_by_command(&mut app, HISTORY_BRUSH_HIDDEN);
}

#[test]
fn lock_all_and_lock_image_pixels() {
    for lock in ["all", "pixels"] {
        let mut app = app(Tool::HistoryBrush);
        app.run("layer.lockLayers", json!({ lock: true })).unwrap();
        assert_alert(&mut app, HISTORY_BRUSH_LOCKED);
        refused_by_command(&mut app, HISTORY_BRUSH_LOCKED);
    }
}

#[test]
fn a_group_is_active() {
    let mut app = app(Tool::HistoryBrush);
    app.run("layer.new.group", json!({})).unwrap();
    assert_alert(&mut app, HISTORY_BRUSH_GROUP);
    refused_by_command(&mut app, HISTORY_BRUSH_GROUP);
}

#[test]
fn the_canvas_size_changed() {
    let mut app = app(Tool::HistoryBrush);
    app.run("image.canvasSize", json!({"width": 80, "height": 64, "anchor": "topLeft"})).unwrap();
    assert_alert(&mut app, HISTORY_BRUSH_CANVAS_SIZE);
    refused_by_command(&mut app, HISTORY_BRUSH_CANVAS_SIZE);
}

#[test]
fn no_source_is_set() {
    let mut app = app(Tool::HistoryBrush);
    let snap = app.run("history.newSnapshot", json!({})).unwrap()["snapshot"].clone();
    app.run("history.setSource", json!({"snapshot": snap})).unwrap();
    app.run("history.deleteSnapshot", json!({"snapshot": snap})).unwrap();
    assert_alert(&mut app, HISTORY_BRUSH_NO_SOURCE);
    refused_by_command(&mut app, HISTORY_BRUSH_NO_SOURCE);
}

#[test]
fn the_source_state_lacks_the_target_layer() {
    let mut app = app(Tool::HistoryBrush);
    // Row 1 holds the Background and the first Layer 1; this new layer is missing from it.
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("history.setSource", json!({"state": 1})).unwrap();
    assert_alert(&mut app, HISTORY_BRUSH_LACKS_LAYER);
    refused_by_command(&mut app, HISTORY_BRUSH_LACKS_LAYER);
}

#[test]
fn a_stroke_from_a_valid_source_paints() {
    let mut app = app(Tool::HistoryBrush);
    app.run("edit.fill", json!({"color": "#0000dc"})).unwrap();
    app.run("history.setSource", json!({"state": 2})).unwrap();
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert!(!app.ui.status_error, "{:?}", app.ui.status);
    assert_eq!(steps(&app), before + 1);
}
