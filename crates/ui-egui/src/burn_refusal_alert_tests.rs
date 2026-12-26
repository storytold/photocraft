//! #12672: when the Burn tool can't work on the layer (a hidden target layer, Lock All, Lock Image
//! Pixels, a group's pixels), a press opens the reference application's alert with OK and changes
//! nothing; Lock position still burns. The Brush keeps its alerts, the other tools keep today's
//! behaviour.

use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused, steps, stroke};
use super::*;

#[test]
fn a_hidden_target_layer() {
    let mut app = app(Tool::Burn);
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    refused(&mut app, "Could not use the burn tool because the target layer is hidden.");
    assert!(app.ui.status.is_empty() || !app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);
}

#[test]
fn lock_all_and_lock_image_pixels() {
    // Both are the one "the layer is locked." alert in the reference application.
    for lock in ["all", "pixels"] {
        let mut app = app(Tool::Burn);
        app.run("layer.lockLayers", json!({ lock: true })).unwrap();
        refused(&mut app, "Could not use the burn tool because the layer is locked.");
    }
}

#[test]
fn a_group_is_active() {
    let mut app = app(Tool::Burn);
    app.run("layer.new.group", json!({})).unwrap();
    refused(&mut app, "Could not use the burn tool because the pixels in a group cannot be edited without merging the group.");
}

#[test]
fn lock_position_still_burns() {
    let mut app = app(Tool::Burn);
    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "Lock position is no refusal: {:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1, "the stroke was applied");
}
