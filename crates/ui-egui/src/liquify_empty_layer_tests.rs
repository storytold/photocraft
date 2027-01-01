//! Liquify on a pixel layer with nothing to warp (#30786).

use std::sync::Arc;

use photocraft_engine::distort_cmds::LIQUIFY;
use serde_json::json;

use crate::PhotocraftApp;

fn empty_layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    app
}

#[test]
fn the_menu_and_command_explain_the_empty_layer_without_editing() {
    let mut app = empty_layer();
    let ctx = app.ctx().clone();
    assert!(crate::menus::is_enabled(&app, LIQUIFY));
    let state = app.session.active().unwrap();
    let doc = Arc::clone(&state.doc);
    let steps = state.history.past_len();
    let refused = app.run(LIQUIFY, json!({})).unwrap_err();
    assert!(refused.contains("empty"), "{refused}");
    let stroke = json!({"tool": "forwardWarp", "size": 20, "points": [[15, 20], [24, 20]]});
    assert_eq!(app.run(LIQUIFY, json!({"strokes": [stroke]})).unwrap_err(), refused);
    assert_eq!(crate::menus::invoke(&mut app, &ctx, LIQUIFY, json!({})).unwrap_err(), refused);
    assert!(crate::liquify_ui::describe(&app).is_none());
    let dialogs = app.framework.dialogs.open_dialogs();
    assert_eq!(dialogs.len(), 1);
    assert_eq!(dialogs[0].fields.as_ref().unwrap()["message"], refused);
    let state = app.session.active().unwrap();
    assert!(Arc::ptr_eq(&state.doc, &doc));
    assert_eq!(state.history.past_len(), steps);
}

#[test]
fn a_named_filter_mask_target_on_an_empty_layer_is_refused_as_the_layers_pixels() {
    let mut app = empty_layer();
    let state = app.session.active().unwrap();
    let doc = Arc::clone(&state.doc);
    let steps = state.history.past_len();
    let refused = app.run(LIQUIFY, json!({})).unwrap_err();
    assert!(refused.contains("empty"), "{refused}");
    let stroke = json!({"tool": "forwardWarp", "size": 20, "points": [[15, 20], [24, 20]]});
    assert_eq!(app.run(LIQUIFY, json!({"target": "filterMask"})).unwrap_err(), refused);
    assert_eq!(app.run(LIQUIFY, json!({"target": "filterMask", "strokes": [stroke]})).unwrap_err(), refused);
    let state = app.session.active().unwrap();
    assert!(Arc::ptr_eq(&state.doc, &doc));
    assert_eq!(state.history.past_len(), steps);
}

#[test]
fn liquify_checks_the_requested_layer_and_leaves_other_targets_alone() {
    let mut app = empty_layer();
    let empty = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 4, "y": 2, "width": 1, "height": 1})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let painted = app.session.active().unwrap().active_layer.unwrap();
    assert!(app.run(LIQUIFY, json!({"layer": empty.0})).unwrap_err().contains("empty"));
    app.run("layer.select", json!({"layer": empty.0})).unwrap();
    app.run(LIQUIFY, json!({"layer": painted.0})).unwrap();
    app.run(LIQUIFY, json!({"layer": painted.0, "target": "filterMask"})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run(LIQUIFY, json!({"target": "mask"})).unwrap();
    let ctx = app.ctx().clone();
    crate::liquify_ui::open(&mut app, &ctx).unwrap();
    assert!(crate::liquify_ui::describe(&app).is_some());
}
