//! #11924: when the Color Replacement tool can't paint (a hidden target layer, Lock All, a group),
//! a press opens the reference application's alert with OK and changes nothing. Lock transparent
//! pixels still recolours. Other tools keep their alerts.

use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused, steps, stroke};
use super::*;

#[test]
fn a_hidden_target_layer() {
    let mut app = app(Tool::ColorReplacement);
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    refused(&mut app, "Could not use the Color Replacement tool because the target layer is hidden.");
    assert!(app.ui.status.is_empty() || !app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);
    assert_eq!(photocraft_engine::hidden_target::HIDDEN, "Could not complete your request because the target layer is hidden.", "the shared text is unchanged");
}

#[test]
fn a_group_is_active() {
    let mut app = app(Tool::ColorReplacement);
    app.run("layer.new.group", json!({})).unwrap();
    refused(&mut app, "Could not use the Color Replacement tool because the target is a group.");
}

#[test]
fn lock_transparent_pixels_still_recolours() {
    let mut app = app(Tool::ColorReplacement);
    app.run("layer.lockLayers", json!({"transparency": true})).unwrap();
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "no refusal: {:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1, "the stroke was applied");
}
