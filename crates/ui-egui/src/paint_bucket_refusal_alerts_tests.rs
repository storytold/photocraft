//! #12537: when the Paint Bucket can't fill (a hidden target layer, Lock All or Lock Image Pixels,
//! a group active), a click opens the reference application's alert with OK and fills nothing: no
//! History step, the target layer stays selected. Lock transparent pixels and Lock position still
//! fill; a pixel layer inside a group fills normally; a group's targeted layer mask is not refused
//! and takes today's step-without-fill. The Brush's alerts (Lock all only) and the other tools
//! stay as they are.

use egui::Modifiers;
use serde_json::json;

use super::brush_refusal_alert_tests::{alerts, app, steps};
use super::*;
use crate::canvas::{ToolEvent, tool_event};

/// A Paint Bucket click on the painted layer.
fn click(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Down { x: 30.0, y: 30.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 30.0, y: 30.0 }, Modifiers::NONE);
}

/// The active layer's pixel at the click point; a group has no surface, hence `None`.
fn pixel(app: &PhotocraftApp) -> Option<[f32; 4]> {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap())?.surface().map(|s| s.rgba(30, 30))
}

#[test]
fn lock_transparent_pixels_still_fills_the_opaque_pixels() {
    let mut app = app(Tool::PaintBucket);
    app.run("layer.lockLayers", json!({"transparency": true})).unwrap();
    let before = steps(&app);
    click(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1);
    let [r, g, b, a] = pixel(&app).unwrap();
    assert!(a > 0.99 && r < 0.01 && g < 0.01 && b < 0.01, "the opaque region filled black: {:?}", [r, g, b, a]);
}

#[test]
fn a_group_s_targeted_mask_takes_a_step_that_fills_nothing() {
    // Not measured: keeps today's behaviour as a whole. Measured on `main` before and after this
    // change: the click opens no alert (the alert path only speaks for pixel targets), the engine
    // adds one "Paint Bucket" state, and its command answers `filled: true` while leaving the
    // all-white mask's samples as they are - all pinned here, so the name says exactly what today
    // is: a step, and no fill.
    let mut app = app(Tool::PaintBucket);
    app.run("layer.new.group", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.ui.mask_target = true;
    app.sync_mask_targets();
    assert_eq!(crate::canvas::paint_target(&app), json!("mask"), "the group's mask is targeted");
    let before = steps(&app);
    click(&mut app);
    assert!(alerts(&app).is_empty(), "no refusal alert on a mask target: {:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1, "the engine's own step lands as today");
    let labels = app.run("document.inspect", json!({})).unwrap()["history"].as_array().cloned().unwrap_or_default();
    assert_eq!(labels.last(), Some(&json!("Paint Bucket")), "the step the click added carries the engine's own label");
    // The command's own answer, pinned once through the engine: it claims a fill and writes nothing.
    let reply = app.run("paint.bucket", json!({"x": 30, "y": 30, "target": "mask"})).unwrap();
    assert_eq!(reply["filled"], json!(true), "the engine reports filled: true, as on main");
    assert_eq!(steps(&app), before + 2, "and that call adds its step too");
    let st = app.session.active().unwrap();
    let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap();
    for (x, y) in [(30, 30), (2, 2), (61, 61)] {
        assert_eq!(mask.surface.sample_channel(x, y, 0), 1.0, "the mask samples stay white at ({x}, {y}) as on main");
    }
}
