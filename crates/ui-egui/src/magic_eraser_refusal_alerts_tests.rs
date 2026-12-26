//! #12020: when the Magic Eraser can't erase (a hidden target layer, Lock All or Lock Image Pixels,
//! a group), a click opens the reference application's alert with OK and erases nothing. Lock
//! position still erases; Lock transparent pixels still fills the matched area with the background
//! colour.

use egui::Modifiers;
use serde_json::json;

use super::brush_refusal_alert_tests::{alerts, app, refused, steps};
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
