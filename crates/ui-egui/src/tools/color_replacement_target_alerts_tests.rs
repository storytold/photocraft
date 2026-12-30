//! #17782: the Color Replacement tool recolours a pixel layer's full colour composite only. A press on a layer mask,
//! an adjustment layer (its mask or its content), a group's mask, an alpha channel or the Quick Mask opens the
//! reference application's alert with OK and changes nothing; the target decides before the hidden, locked and 32-bit
//! checks. A vector-mask-only layer still paints its pixels.

use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused, steps, stroke};
use super::*;

const MASK: &str = "Could not use the Color Replacement tool because it only works in full color modes.";
const ADJUSTMENT: &str = "Could not use the Color Replacement tool because the target is an adjustment layer.";
const GROUP: &str = "Could not use the Color Replacement tool because the target is a group.";
const ALPHA: &str = "Could not use the Color Replacement tool because it does not work with alpha channels.";

/// The fixture's painted layer with a Reveal All mask, the mask targeted.
fn masked() -> Box<PhotocraftApp> {
    let mut app = app(Tool::ColorReplacement);
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.ui.mask_target = true;
    app.sync_views();
    app
}

/// A Levels adjustment layer above the painted layer, its Reveal All mask targeted.
fn levels() -> Box<PhotocraftApp> {
    let mut app = app(Tool::ColorReplacement);
    app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    app.sync_views();
    assert!(app.ui.mask_target, "a new adjustment layer targets its mask");
    app
}

/// The error `paint.colorReplacement` returns for a short stroke with `target`.
fn command_error(app: &mut PhotocraftApp, target: serde_json::Value) -> String {
    let before = steps(app);
    let err = app.session.execute("paint.colorReplacement", json!({"points": [[20, 32], [44, 32]], "target": target})).unwrap_err().to_string();
    assert_eq!(steps(app), before, "no History state");
    err
}

/// The target decides first: the mask of a disabled, hidden and locked layer in a 32-bit document gets the mask text too.
#[test]
fn a_layer_mask_whatever_the_layer_and_the_document() {
    let mut app = masked();
    refused(&mut app, MASK);
    assert!(!app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);

    let id = active(&app);
    app.run("image.mode.bits32", json!({})).unwrap();
    app.run("layer.layerMask.enabled", json!({"layer": id, "enabled": false})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    app.ui.mask_target = true;
    refused(&mut app, MASK);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    app.ui.mask_target = true;
    refused(&mut app, MASK);
    assert_eq!(command_error(&mut app, json!("mask")), MASK);
}

#[test]
fn an_adjustment_layer_mask_and_content() {
    let mut app = levels();
    refused(&mut app, ADJUSTMENT);
    app.run("channel.target.composite", json!({})).unwrap();
    assert!(!app.ui.mask_target, "the content is targeted");
    refused(&mut app, ADJUSTMENT);
    assert_eq!(command_error(&mut app, json!("mask")), ADJUSTMENT);
    assert_eq!(command_error(&mut app, json!("pixels")), ADJUSTMENT);
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    app.ui.mask_target = true;
    refused(&mut app, ADJUSTMENT);
}

#[test]
fn a_group_mask() {
    let mut app = app(Tool::ColorReplacement);
    app.run("layer.new.group", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.ui.mask_target = true;
    app.sync_views();
    refused(&mut app, GROUP);
    assert_eq!(command_error(&mut app, json!("mask")), GROUP);
}

#[test]
fn an_alpha_channel_and_the_quick_mask() {
    let mut alpha = app(Tool::ColorReplacement);
    alpha.run("channel.new", json!({"name": "Alpha", "fill": "white"})).unwrap();
    alpha.run("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    refused(&mut alpha, ALPHA);
    assert_eq!(command_error(&mut alpha, json!({"channel": 0})), ALPHA);

    alpha.run("channel.target.composite", json!({})).unwrap();
    alpha.run("select.editInQuickMaskMode", json!({})).unwrap();
    alpha.sync_views();
    assert_eq!(crate::canvas::paint_target(&alpha), json!("quickMask"));
    refused(&mut alpha, ALPHA);
    assert_eq!(command_error(&mut alpha, json!("quickMask")), ALPHA);
}

#[test]
fn a_vector_mask_only_layer_still_paints_its_pixels() {
    let mut app = app(Tool::ColorReplacement);
    app.run("layer.vectorMask.revealAll", json!({})).unwrap();
    app.sync_views();
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "no alert: {:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1, "the stroke was applied");
}
