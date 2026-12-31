//! #12965: when the Smudge tool can't work on the layer (a hidden target layer, Lock All, Lock
//! Image Pixels, a group's pixels), a press opens the reference application's alert with OK and
//! changes nothing; Lock position still smudges. The Brush keeps its alerts, the other tools keep
//! today's behaviour.

use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused, stroke};
use super::*;

#[test]
fn a_hidden_target_layer() {
    let mut app = app(Tool::Smudge);
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    refused(&mut app, "Could not use the smudge tool because the target layer is hidden.");
    assert!(app.ui.status.is_empty() || !app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);
}

#[test]
fn the_brush_keeps_todays_lock_image_pixels() {
    // The Brush names itself for Lock Image Pixels (#32201).
    let mut app = self::app(Tool::Brush);
    app.run("layer.lockLayers", json!({"pixels": true})).unwrap();
    stroke(&mut app);
    assert_eq!(alerts(&app), ["Could not use the brush tool because the layer is locked."]);
}
