//! #12672: when the Burn tool can't work on the layer (a hidden target layer, Lock All, Lock Image
//! Pixels, a group's pixels, or several layers selected, #33250), a press opens the reference application's alert with OK and changes
//! nothing; Lock position still burns. The Brush keeps its alerts, the other tools keep today's
//! behaviour.

use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused, steps, stroke};
use super::*;
use crate::control::{ControlRequest, Reply, handle};

#[test]
fn a_hidden_target_layer() {
    let mut app = app(Tool::Burn);
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    refused(&mut app, "Could not use the burn tool because the target layer is hidden.");
    assert!(app.ui.status.is_empty() || !app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);
}

/// #33248: only the layer's own eye stops a Burn press on its pixels. With Alt the stroke dodges, which stays refused, as
/// does its mask targeted in the Layers panel.
#[test]
fn a_layer_in_a_hidden_group_burns() {
    let mut app = app(Tool::Burn);
    let id = active(&app);
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("layer.groupLayers", json!({})).unwrap();
    let group = active(&app);
    app.run("layer.setProps", json!({"layer": group, "visible": false})).unwrap();
    app.run("layer.select", json!({"layer": id})).unwrap();
    app.sync_views();
    app.ui.mask_target = true;
    refused(&mut app, "Could not use the burn tool because the target layer is hidden.");
    app.ui.mask_target = false;
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1, "the stroke was applied");
    crate::canvas::tool_event(&mut app, crate::canvas::ToolEvent::Down { x: 20.0, y: 32.0, pressure: 1.0 }, egui::Modifiers::ALT);
    assert_eq!(alerts(&app), ["Could not use the burn tool because the target layer is hidden."]);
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

/// #33250: with two layers selected the press burned the active one without a word.
#[test]
fn two_layers_are_selected() {
    let mut app = app(Tool::Burn);
    let first = active(&app);
    app.run("layer.new.layer", json!({})).unwrap();
    let second = active(&app);
    app.run("layer.select", json!({"layers": [second, first]})).unwrap();
    app.sync_views();
    let doc = std::sync::Arc::clone(&app.session.active().unwrap().doc);
    refused(&mut app, "Could not use the burn tool because more than one layer is selected.");
    assert!(std::sync::Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "no layer changed");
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

#[test]
fn the_alert_is_listed_and_confirmed_over_the_control_channel() {
    let ctx = egui::Context::default();
    let mut app = app(Tool::Burn);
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
    assert_eq!(dialog["fields"]["message"], "Could not use the burn tool because the layer is locked.", "{inspect}");
    assert_eq!(call("ui.dialog.confirm", json!({"dialog": dialog["id"]}))["ok"], true);
    assert!(alerts(&app).is_empty());
}

#[test]
fn the_brush_and_the_other_tools_keep_their_own_alerts() {
    // The Brush names itself for Lock Image Pixels (#32201).
    let mut app = self::app(Tool::Brush);
    app.run("layer.lockLayers", json!({"pixels": true})).unwrap();
    stroke(&mut app);
    assert_eq!(alerts(&app), ["Could not use the brush tool because the layer is locked."]);
    // Blur also reports a hidden pixel layer at press time (#12653).
    let mut app = self::app(Tool::Blur);
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    stroke(&mut app);
    assert_eq!(alerts(&app), ["Could not use the blur tool because the target layer is hidden."]);
    assert_eq!(tool_name(&app, Tool::Blur), Some("blur tool"));
}
