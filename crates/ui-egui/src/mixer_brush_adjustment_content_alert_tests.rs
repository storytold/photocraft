//! #17750: with an adjustment layer's own content targeted (not its mask), a Mixer Brush click
//! opens the alert "Could not use the Mixer Brush tool because the content of the layer is not
//! directly editable." with OK; the mask is unchanged and no History state is added. With the mask
//! targeted the Mixer Brush paints the mask as before. `paint.mixerBrush` with the content targeted
//! returns an error.

use serde_json::json;

use super::brush_refusal_alert_tests::{alerts, app, refused, steps, stroke};
use super::*;

const CONTENT_ALERT: &str = "Could not use the Mixer Brush tool because the content of the layer is not directly editable.";

/// The fixture's painted layer, then an Invert adjustment layer above it with its Reveal All mask.
fn invert() -> Box<PhotocraftApp> {
    let mut app = app(Tool::MixerBrush);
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
fn the_content_targeted_gets_the_alert_and_the_mask_stays() {
    let mut app = invert();
    app.run("channel.target.composite", json!({})).unwrap();
    assert!(!app.ui.mask_target, "the content is targeted");
    assert_eq!(crate::canvas::paint_target(&app), json!("pixels"), "the stroke is not redirected to the mask");
    refused(&mut app, CONTENT_ALERT);
    assert_eq!(mask_level(&app, 32, 32), 1.0, "the mask stays white");
}

#[test]
fn the_mask_targeted_is_painted_as_before() {
    let mut app = invert();
    assert!(app.ui.mask_target, "a new adjustment layer targets its mask");
    assert_eq!(crate::canvas::paint_target(&app), json!("mask"));
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "no alert: {:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1, "one Mixer Brush state");
    assert!(mask_level(&app, 32, 32) < 1.0, "the mask is painted");
}

#[test]
fn paint_mixer_brush_with_the_content_targeted_returns_an_error() {
    let mut app = invert();
    app.run("channel.target.composite", json!({})).unwrap();
    let before = steps(&app);
    let before_mask = mask_level(&app, 32, 32);
    let target = crate::canvas::paint_target(&app);
    assert_eq!(target, json!("pixels"));
    let err = app.session.execute("paint.mixerBrush", json!({"points": [[32.0, 32.0, 1.0]], "target": target})).unwrap_err().to_string();
    // The engine's own text: "not a pixel layer" on this base, the alert's wording once the engine refusal of #19550 is in.
    assert!(err == "not a pixel layer" || err == CONTENT_ALERT, "refusal is the engine's exact text: {err}");
    assert_eq!(mask_level(&app, 32, 32), before_mask);
    assert_eq!(steps(&app), before);
}

/// The selected tool decides where a stroke goes, not where a menu command does: with the Mixer Brush
/// selected, Fill and Invert still edit the adjustment layer's mask (#17750).
#[test]
fn menu_commands_still_edit_the_mask_with_the_mixer_brush_selected() {
    for (command, params) in [("edit.fill", json!({"contents": "black"})), ("image.adjustments.invert", json!({}))] {
        let mut app = invert();
        app.run("channel.target.composite", json!({})).unwrap();
        app.run(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
        assert!(mask_level(&app, 32, 32) < 1.0, "{command} edits the mask");
    }
}

/// A scripted stroke that names no target is not sent to the adjustment layer's mask either,
/// whichever tool is selected (#17750).
#[test]
fn a_scripted_mixer_stroke_with_the_content_targeted_leaves_the_mask() {
    let mut app = invert();
    app.ui.tool = Tool::Brush;
    app.run("channel.target.composite", json!({})).unwrap();
    let before = steps(&app);
    assert!(app.run("paint.mixerBrush", json!({"points": [[32.0, 32.0, 1.0]]})).is_err());
    assert_eq!((mask_level(&app, 32, 32), steps(&app)), (1.0, before));
}

/// An Invert adjustment layer with no mask keeps its old press: no content alert (not measured).
#[test]
fn a_maskless_invert_keeps_the_old_press() {
    let mut app = invert();
    app.run("layer.layerMask.delete", json!({})).unwrap();
    app.run("channel.target.composite", json!({})).unwrap();
    stroke(&mut app);
    assert!(!alerts(&app).iter().any(|a| a.contains(CONTENT_ALERT)), "{:?}", alerts(&app));
}

/// With every colour channel hidden, an untargeted scripted Mixer stroke on Invert content is not sent to the mask.
#[test]
fn hidden_colour_channels_do_not_send_a_mixer_stroke_to_the_mask() {
    let mut app = invert();
    app.run("channel.target.composite", json!({})).unwrap();
    app.run("channel.setVisible", json!({"channel": "composite", "visible": false})).unwrap();
    let before = steps(&app);
    assert!(app.run("paint.mixerBrush", json!({"points": [[32.0, 32.0, 1.0]]})).is_err());
    assert_eq!((mask_level(&app, 32, 32), steps(&app)), (1.0, before));
}

/// Other adjustment kinds were not measured: on Levels with its content targeted the Mixer Brush still paints the
/// mask, as before.
#[test]
fn a_levels_layer_keeps_painting_its_mask() {
    let mut app = app(Tool::MixerBrush);
    app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    app.sync_views();
    app.run("channel.target.composite", json!({})).unwrap();
    assert_eq!(crate::canvas::paint_target(&app), json!("mask"));
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "no alert: {:?}", alerts(&app));
    assert!(mask_level(&app, 32, 32) < 1.0, "the mask is painted");
}

/// The exception follows the layer the script names, not the active one: a named masked Levels layer keeps its
/// mask fallback while Invert content is active.
#[test]
fn a_named_levels_layer_keeps_its_mask_fallback_with_invert_active() {
    let mut app = app(Tool::MixerBrush);
    app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    let levels = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    app.sync_views();
    app.run("channel.target.composite", json!({})).unwrap();
    let named = app.with_mask_target("paint.mixerBrush", json!({"layer": levels.0}));
    assert_eq!(named["target"], json!("mask"));
    let active = app.with_mask_target("paint.mixerBrush", json!({}));
    assert!(active.get("target").is_none(), "the active Invert content keeps its refusal");
}
