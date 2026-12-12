//! #17563: with an adjustment layer's own content targeted (not its mask), a Pencil click opens the
//! alert "Could not use the pencil because the content of the layer is not directly editable." with
//! OK; nothing is painted and no History state is added. With the mask targeted the Pencil paints
//! the mask as before, and selecting an adjustment layer still targets its mask by default.

use serde_json::json;

use super::brush_refusal_alert_tests::{alerts, app, refused, steps, stroke};
use super::*;

const CONTENT_ALERT: &str = "Could not use the pencil because the content of the layer is not directly editable.";

/// The fixture's painted layer, then an Invert adjustment layer above it with its Reveal All mask.
fn invert_adjustment() -> Box<PhotocraftApp> {
    let mut app = app(Tool::Pencil);
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    app.sync_views();
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(matches!(layer.content, photocraft_doc::LayerContent::Adjustment(_)) && layer.mask.is_some());
    app
}

fn mask_level(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.pixel(x, y)[0]
}

#[test]
fn adjustment_content_targeted_gets_the_alert_with_or_without_a_mask() {
    let mut app = invert_adjustment();
    app.run("channel.target.composite", json!({})).unwrap();
    assert!(!app.ui.mask_target, "the content is targeted");
    refused(&mut app, CONTENT_ALERT);
    assert_eq!(mask_level(&app, 32, 32), 1.0, "the mask stays white");

    // Also when the adjustment layer has no mask.
    app.run("layer.layerMask.delete", json!({})).unwrap();
    app.sync_views();
    assert!(!app.ui.mask_target);
    refused(&mut app, CONTENT_ALERT);
}

#[test]
fn adjustment_mask_targeted_still_paints_and_default_selection_targets_mask() {
    let mut app = invert_adjustment();
    assert!(app.ui.mask_target, "a new adjustment layer targets its mask");
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "no alert: {:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1, "one Pencil Tool state");
    assert_eq!(mask_level(&app, 32, 32), 0.0, "the mask is painted black");

    // Returning from content to mask lets the Pencil paint again.
    app.run("channel.target.composite", json!({})).unwrap();
    app.run("channel.target.layerMask", json!({})).unwrap();
    assert!(app.ui.mask_target);
    app.run("tools.setColors", json!({"foreground": "#ffffff"})).unwrap();
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty());
    assert_eq!(steps(&app), before + 1);
    assert_eq!(mask_level(&app, 32, 32), 1.0, "the mask is painted white again");
}

#[test]
fn a_targeted_vector_mask_keeps_painting_the_layer_mask() {
    // With both masks and the vector mask's thumbnail targeted, the content is not the target.
    let mut app = invert_adjustment();
    app.run("layer.vectorMask.revealAll", json!({})).unwrap();
    app.sync_views();
    assert!(app.ui.vector_mask_target && !app.ui.mask_target, "the vector mask is targeted");
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "no alert: {:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1, "one Pencil Tool state");
    assert!(mask_level(&app, 32, 32) < 1.0, "the layer mask is painted");
}
