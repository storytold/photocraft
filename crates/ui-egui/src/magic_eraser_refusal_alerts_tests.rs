//! #12020: when the Magic Eraser can't erase (a hidden target layer, Lock All or Lock Image Pixels,
//! a group), a click opens the reference application's alert with OK and erases nothing. Lock
//! position still erases; Lock transparent pixels still fills the matched area with the background
//! colour.

use egui::Modifiers;
use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused, steps};
use super::*;
use crate::canvas::{ToolEvent, tool_event};

/// A Magic Eraser click on the painted layer.
fn click(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Down { x: 30.0, y: 30.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 30.0, y: 30.0 }, Modifiers::NONE);
}

fn pixel(app: &PhotocraftApp) -> [f32; 4] {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(30, 30)
}

#[test]
fn quick_mask() {
    let mut app = app(Tool::MagicEraser);
    app.run("select.editInQuickMaskMode", json!({})).unwrap();
    app.sync_views();
    let before = pixel(&app);
    refused(&mut app, photocraft_engine::eraser_cmds::MAGIC_ERASER_QUICK_MASK_ERROR);
    assert_eq!(pixel(&app), before, "the layer behind the mask is unchanged");
    // Back on the layer the tool erases again.
    app.run("select.editInQuickMaskMode", json!({})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.sync_views();
    click(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(pixel(&app)[3], 0.0, "erased");
}

/// #34062: the click used to erase the layer behind the targeted mask or alpha channel.
#[test]
fn a_layer_mask_or_an_alpha_channel_is_the_target() {
    let mut app = app(Tool::MagicEraser);
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.ui.mask_target = true;
    app.sync_views();
    let doc = app.session.active().unwrap().doc.clone();
    refused(&mut app, "Could not use the magic eraser because the target channels do not cover the composite.");
    assert!(std::sync::Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "the layer and its mask are unchanged");
    // On a hidden layer the hidden alert comes first, as it did.
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    refused(&mut app, "Could not use the magic eraser because the target layer is hidden.");
    app.run("layer.setProps", json!({"layer": id, "visible": true})).unwrap();

    app.ui.mask_target = false;
    app.run("channel.new", json!({"name": "A1"})).unwrap();
    app.run("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    app.sync_views();
    let doc = app.session.active().unwrap().doc.clone();
    refused(&mut app, "Could not use the magic eraser because it does not work with alpha channels.");
    assert!(std::sync::Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "the layer and the channel are unchanged");

    // With the layer itself as the target the tool erases, its mask notwithstanding.
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    app.sync_views();
    click(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(pixel(&app)[3], 0.0, "erased");
}

/// The targeted mask is the active layer's, so a script that names another layer erases that one.
#[test]
fn another_named_layer_is_erased_while_the_active_mask_is_the_target() {
    let mut app = app(Tool::MagicEraser);
    let below = active(&app);
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.ui.mask_target = true;
    app.sync_views();
    let top = active(&app);
    app.run("paint.magicEraser", json!({"x": 30, "y": 30, "layer": top})).unwrap_err();
    app.run("paint.magicEraser", json!({"x": 30, "y": 30, "layer": below})).unwrap();
    app.run("layer.select", json!({"layer": below})).unwrap();
    assert_eq!(pixel(&app)[3], 0.0, "erased");
}

#[test]
fn lock_transparent_pixels_fills_with_the_background_colour() {
    let mut app = app(Tool::MagicEraser);
    app.run("tools.setColors", json!({"background": "#ffffff"})).unwrap();
    app.run("layer.lockLayers", json!({"transparency": true})).unwrap();
    let before = steps(&app);
    click(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1);
    let [r, g, b, a] = pixel(&app);
    assert!(a > 0.99 && r > 0.99 && g > 0.99 && b > 0.99, "filled with white: {:?}", [r, g, b, a]);
}
