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

/// #33975: the press painted on the active one of the selected layers without a word.
#[test]
fn several_selected_layers_until_one_is_selected() {
    let mut app = app(Tool::HistoryBrush);
    let painted = active(&app);
    app.run("layer.new.layer", json!({})).unwrap();
    let empty = active(&app);
    // Row 2 holds the painted layer, so only the selection can refuse the press.
    app.run("history.setSource", json!({"state": 2})).unwrap();
    app.run("layer.select", json!({"layers": [empty, painted]})).unwrap();
    app.sync_views();
    let doc = std::sync::Arc::clone(&app.session.active().unwrap().doc);
    assert_alert(&mut app, "Could not use the history brush because more than one layer is selected.");
    assert!(std::sync::Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "nothing painted");

    app.run("layer.select", json!({"layer": painted})).unwrap();
    app.sync_views();
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1, "one selected layer paints");
}

/// Not measured (#33975): a hidden or locked active layer keeps its own alert when several layers are selected.
#[test]
fn several_selected_layers_keep_the_hidden_and_lock_alerts() {
    for (prop, expected) in [("visible", HISTORY_BRUSH_HIDDEN), ("locked", HISTORY_BRUSH_LOCKED)] {
        let mut app = app(Tool::HistoryBrush);
        let painted = active(&app);
        app.run("layer.new.layer", json!({})).unwrap();
        let empty = active(&app);
        app.run("history.setSource", json!({"state": 2})).unwrap();
        app.run("layer.select", json!({"layers": [empty, painted]})).unwrap();
        if prop == "visible" {
            let target = active(&app);
            app.run("layer.setProps", json!({"layer": target, "visible": false})).unwrap();
        } else {
            app.run("layer.lockLayers", json!({"all": true})).unwrap();
        }
        app.sync_views();
        assert!(app.session.active().unwrap().selected_layers().len() > 1, "several layers stay selected");
        assert_alert(&mut app, expected);
    }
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
fn the_canvas_size_refusal_outranks_lock_all() {
    // The command resolves the source before the layer's locks, so the press refuses the same way.
    let mut app = app(Tool::HistoryBrush);
    app.run("layer.lockLayers", json!({ "all": true })).unwrap();
    app.run("image.canvasSize", json!({"width": 80, "height": 64, "anchor": "topLeft"})).unwrap();
    assert_alert(&mut app, HISTORY_BRUSH_CANVAS_SIZE);
    refused_by_command(&mut app, HISTORY_BRUSH_CANVAS_SIZE);
}

#[test]
fn a_hidden_target_in_an_indexed_document_keeps_the_generic_refusal() {
    // Indexed documents were not measured (#12850): the generic hidden refusal stands, in the command too.
    let mut app = app(Tool::HistoryBrush);
    app.run("image.mode.indexedColor", json!({})).unwrap();
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "no modal in an Indexed document: {:?}", alerts(&app));
    assert!(app.ui.status_error, "the status bar carries the generic refusal: {:?}", app.ui.status);
    assert_eq!(app.ui.status, photocraft_engine::hidden_target::HIDDEN, "not the measured History Brush text");
    let e = app.session.execute("paint.historyBrush", json!({"points": [[20, 32]], "size": 12, "hardness": 100})).unwrap_err().to_string();
    assert!(e.contains(photocraft_engine::hidden_target::HIDDEN), "{e}");
    assert!(!e.contains(HISTORY_BRUSH_HIDDEN), "{e}");
}

#[test]
fn a_solid_fill_layer_offers_rasterizing_before_source_refusals() {
    // The fill has no pixels in the source state, but the press must offer to rasterize it first.
    let mut app = app(Tool::HistoryBrush);
    app.run("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})).unwrap();
    app.ui.mask_target = false;
    app.sync_mask_targets();
    let before = steps(&app);
    stroke(&mut app);
    assert!(crate::dialogs::alerts::prompt_tagged::<crate::dialogs::rasterize_prompt::Rasterize>(&app).is_some(), "the rasterize question opens");
    let shown = alerts(&app);
    assert!(!shown.iter().any(|m| m == HISTORY_BRUSH_LACKS_LAYER), "no source refusal before the prompt: {shown:?}");
    assert_eq!(steps(&app), before, "nothing painted");
}

#[test]
fn a_bit_depth_change_is_an_alert_not_a_status_bar_error() {
    // The source is 8-bit, the document now 16-bit: the History Brush's format refusals are alerts with OK on a
    // layer's pixels (#18026), and the status bar stays clear.
    let mut app = app(Tool::HistoryBrush);
    app.run("image.mode.bits16", json!({})).unwrap();
    stroke(&mut app);
    assert_eq!(alerts(&app), ["Could not use the history brush because the current bit depth does not match that of the history state."]);
    assert!(!app.ui.status_error, "the status bar does not carry it: {:?}", app.ui.status);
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
