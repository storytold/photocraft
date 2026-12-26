//! #17784: the Color Replacement tool is refused, so the canvas shows the not-allowed cursor before any click, on a
//! pixel or adjustment layer's mask, an alpha channel, the Quick Mask, one colour channel alone and a smart object. The
//! composite and a vector-mask-only layer keep the tip, and the cases the reference was not measured in keep it too.

use craft::behavior::{Cursor, PaintedCursor};
use craft::ui::runtime::windows::WindowHost;
use egui::Modifiers;
use serde_json::{Value, json};

use super::tests::{blocked, pixel_layer};
use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

fn run(app: &mut PhotocraftApp, id: &str, params: Value) {
    app.run(id, params).unwrap();
}

fn assert_blocked(app: &mut PhotocraftApp, what: &str) {
    assert!(blocked(app, Tool::ColorReplacement), "{what}");
}

fn assert_tip(app: &mut PhotocraftApp, what: &str) {
    assert!(!blocked(app, Tool::ColorReplacement), "{what}");
}

/// The pixel layer with a Reveal All mask, the mask targeted.
fn masked() -> Box<PhotocraftApp> {
    let mut app = pixel_layer();
    run(&mut app, "layer.layerMask.revealAll", json!({}));
    app.ui.mask_target = true;
    app
}

#[test]
fn a_pixel_layer_mask_and_an_adjustment_layer_mask() {
    let mut app = masked();
    assert_blocked(&mut app, "pixel layer mask");
    // Back on the layer's composite the tip returns.
    app.ui.mask_target = false;
    assert_tip(&mut app, "composite");

    let mut app = pixel_layer();
    run(&mut app, "layer.newAdjustmentLayer.levels", json!({}));
    assert!(app.ui.mask_target, "a new adjustment layer targets its mask");
    assert_blocked(&mut app, "adjustment layer mask");
}

#[test]
fn an_alpha_channel_and_the_quick_mask() {
    let mut app = pixel_layer();
    run(&mut app, "channel.new", json!({"name": "Alpha", "fill": "white"}));
    run(&mut app, "channel.target", json!({"channel": {"alpha": 0}}));
    assert_blocked(&mut app, "alpha channel");

    let mut app = pixel_layer();
    run(&mut app, "select.editInQuickMaskMode", json!({}));
    assert_blocked(&mut app, "Quick Mask");
}

#[test]
fn one_colour_channel_alone_but_not_two() {
    let mut app = pixel_layer();
    run(&mut app, "channel.target", json!({"channel": "red"}));
    assert_blocked(&mut app, "Red alone");
    // Two colour channels were not measured: the tip as before.
    run(&mut app, "channel.target", json!({"channel": "green", "extend": true}));
    assert_tip(&mut app, "Red and Green");
}

#[test]
fn a_smart_object() {
    let mut app = pixel_layer();
    run(&mut app, "layer.smartObjects.convertToSmartObject", json!({}));
    assert_blocked(&mut app, "smart object");
}

#[test]
fn the_composite_and_a_vector_mask_only_layer_keep_the_tip() {
    let mut app = pixel_layer();
    assert_tip(&mut app, "composite");
    run(&mut app, "layer.vectorMask.revealAll", json!({}));
    assert_tip(&mut app, "vector-mask-only layer");
}

/// With real input: a target that is not refused shows the painted tip, and Caps Lock the precise crosshair.
#[test]
fn the_tip_and_with_caps_lock_the_crosshair() {
    let mut h = harness(Tool::ColorReplacement);
    let mut cursor = |caps| {
        WindowHost::of(&h.ctx).set_caps_lock(Some(caps));
        hover(&mut h, 100.0, 150.0, Modifiers::NONE);
        h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone())
    };
    let tip = cursor(false);
    assert!(matches!(tip, Some(Cursor::Painted(PaintedCursor::Circle { .. } | PaintedCursor::Outline { .. }))), "the tip, got {tip:?}");
    assert_eq!(cursor(true), Some(Cursor::Painted(PaintedCursor::PreciseCrosshair)), "Caps Lock");
}

/// A group's mask, a disabled mask and a hidden or locked layer's mask were not measured.
#[test]
fn unmeasured_masks_keep_the_tip() {
    let mut app = pixel_layer();
    run(&mut app, "layer.new.group", json!({}));
    run(&mut app, "layer.layerMask.revealAll", json!({}));
    app.ui.mask_target = true;
    assert_tip(&mut app, "group mask");

    let mut app = masked();
    run(&mut app, "layer.layerMask.enabled", json!({"enabled": false}));
    app.ui.mask_target = true;
    assert_tip(&mut app, "disabled mask");

    let mut app = masked();
    run(&mut app, "layer.setProps", json!({"visible": false}));
    app.ui.mask_target = true;
    assert_tip(&mut app, "hidden layer's mask");

    let mut app = masked();
    run(&mut app, "layer.lockLayers", json!({"all": true}));
    app.ui.mask_target = true;
    assert_tip(&mut app, "locked layer's mask");
}
