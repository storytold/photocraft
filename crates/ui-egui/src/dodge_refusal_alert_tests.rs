//! #12685: when the Dodge tool can't work on the layer (a hidden target layer, Lock All, Lock Image
//! Pixels, a group's pixels, or several layers selected, #33526), a press opens the reference application's alert with OK and changes
//! nothing. Lock position and Lock transparent pixels still dodge. The Brush keeps its alerts.

use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused, steps, stroke};
use super::*;
use crate::control::{ControlRequest, Reply, handle};

#[test]
fn a_hidden_target_layer() {
    let mut app = app(Tool::Dodge);
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    refused(&mut app, "Could not use the dodge tool because the target layer is hidden.");
    assert!(app.ui.status.is_empty() || !app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);
}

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

/// The same for a hidden group whose mask is the target (the case #12685 marks "not measured"): no alert either (CodeRabbit
/// on #16284).
#[test]
fn a_hidden_group_with_a_mask_target_keeps_the_status_bar_message() {
    let mut app = app(Tool::Dodge);
    app.run("layer.new.group", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    app.ui.mask_target = true;
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "no alert: {:?}", alerts(&app));
    assert!(app.ui.status_error, "the status bar says it: {:?}", app.ui.status);
}

#[test]
fn lock_all_and_lock_image_pixels() {
    for lock in ["all", "pixels"] {
        let mut app = app(Tool::Dodge);
        app.run("layer.lockLayers", json!({ lock: true })).unwrap();
        refused(&mut app, "Could not use the dodge tool because the layer is locked.");
    }
}

#[test]
fn a_group_is_active() {
    let mut app = app(Tool::Dodge);
    app.run("layer.new.group", json!({})).unwrap();
    refused(&mut app, "Could not use the dodge tool because the pixels in a group cannot be edited without merging the group.");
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

#[test]
fn lock_position_and_lock_transparent_pixels_still_dodge() {
    for lock in ["position", "transparency"] {
        let mut app = app(Tool::Dodge);
        app.run("layer.lockLayers", json!({ lock: true })).unwrap();
        let before = steps(&app);
        stroke(&mut app);
        assert!(alerts(&app).is_empty(), "{lock}: no refusal: {:?}", alerts(&app));
        assert_eq!(steps(&app), before + 1, "{lock}: the stroke was applied");
    }
}

#[test]
fn the_alert_is_listed_and_confirmed_over_the_control_channel() {
    let ctx = egui::Context::default();
    let mut app = app(Tool::Dodge);
    app.run("layer.lockLayers", json!({"pixels": true})).unwrap();
    stroke(&mut app);
    let mut call = |method: &str, params: serde_json::Value| {
        let (req, _rx) = ControlRequest::new(method, params);
        match handle(&mut app, &ctx, &req) {
            Reply::Done(v) => v,
            _ => panic!("{method}: expected an immediate reply"),
        }
    };
    let inspect = call("ui.inspect", json!({}));
    let dialog = &inspect["result"]["dialogs"][0];
    assert_eq!(dialog["fields"]["message"], "Could not use the dodge tool because the layer is locked.", "{inspect}");
    assert_eq!(call("ui.dialog.confirm", json!({"dialog": dialog["id"]}))["ok"], true);
    assert!(alerts(&app).is_empty());
}

#[test]
fn the_brush_names_itself_for_lock_image_pixels() {
    let mut app = app(Tool::Brush);
    app.run("layer.lockLayers", json!({"pixels": true})).unwrap();
    stroke(&mut app);
    assert_eq!(alerts(&app), ["Could not use the brush tool because the layer is locked."]);
}
