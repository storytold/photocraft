//! #12685: when the Dodge tool can't work on the layer (a hidden target layer, Lock All, Lock Image
//! Pixels, a group's pixels, or several layers selected, #33526), a press opens the reference application's alert with OK and changes
//! nothing. Lock position and Lock transparent pixels still dodge. The Brush keeps its alerts.

use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused, steps, stroke};
use super::*;

/// #33523: only the layer's own eye stops a Dodge press on its pixels. With Alt the stroke burns, which stays refused, as
/// does its mask targeted in the Layers panel (said in the status bar).
#[test]
fn a_layer_in_a_hidden_group_dodges() {
    let mut app = app(Tool::Dodge);
    let id = active(&app);
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("layer.groupLayers", json!({})).unwrap();
    let group = active(&app);
    app.run("layer.setProps", json!({"layer": group, "visible": false})).unwrap();
    app.run("layer.select", json!({"layer": id})).unwrap();
    app.sync_views();
    let before = steps(&app);
    app.ui.mask_target = true;
    stroke(&mut app);
    assert_eq!(steps(&app), before, "the mask stays refused");
    assert!(app.ui.status_error, "the status bar says it: {:?}", app.ui.status);
    app.ui.mask_target = false;
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1, "the stroke was applied");
    crate::canvas::tool_event(&mut app, crate::canvas::ToolEvent::Down { x: 20.0, y: 32.0, pressure: 1.0 }, egui::Modifiers::ALT);
    assert_eq!(alerts(&app), ["Could not use the dodge tool because the target layer is hidden."]);
}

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

/// #33526: with two layers selected the press dodged the active one without a word.
#[test]
fn two_layers_are_selected() {
    let mut app = app(Tool::Dodge);
    let first = active(&app);
    app.run("layer.new.layer", json!({})).unwrap();
    let second = active(&app);
    app.run("layer.select", json!({"layers": [second, first]})).unwrap();
    app.sync_views();
    let doc = std::sync::Arc::clone(&app.session.active().unwrap().doc);
    refused(&mut app, "Could not use the dodge tool because more than one layer is selected.");
    assert!(std::sync::Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "no layer changed");
}
