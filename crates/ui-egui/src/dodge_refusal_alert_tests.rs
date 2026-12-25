//! #12685: when the Dodge tool can't work on the layer (a hidden target layer, Lock All, Lock Image
//! Pixels, a group's pixels), a press opens the reference application's alert with OK and changes
//! nothing. Lock position and Lock transparent pixels still dodge. The Brush keeps its alerts.

use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused, stroke};
use super::*;

/// Some colour channels targeted still edit the layer's pixels, so a hidden layer gets the alert, as the Burn tool's does.
#[test]
fn a_hidden_layer_with_one_colour_channel_targeted() {
    let mut app = app(Tool::Dodge);
    app.run("channel.target", json!({"channel": "Red"})).unwrap();
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    refused(&mut app, "Could not use the dodge tool because the target layer is hidden.");
}

/// A targeted layer mask on a hidden layer keeps the status-bar refusal: only a pixel target gets the alert (CodeRabbit
/// on #16284).
#[test]
fn a_hidden_layer_with_a_mask_target_keeps_the_status_bar_message() {
    let mut app = app(Tool::Dodge);
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    app.ui.mask_target = true;
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "no alert: {:?}", alerts(&app));
    assert!(app.ui.status_error, "the status bar says it: {:?}", app.ui.status);
}
