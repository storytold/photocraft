//! #12638: when the Art History Brush can't paint, a stroke opens the reference application's
//! alert with OK and paints nothing: at the press for a hidden target layer, Lock All, Lock Image
//! Pixels or a group's pixels; at the release for the source refusals (another canvas size, no
//! source, a target layer the source state lacks). The History Brush has its own alerts for
//! these (#12850) and for its colour-mode and bit-depth refusals (#18026).

use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused, steps, stroke};
use super::*;

/// The fixture's history: 0 Open, 1 New Layer, 2 Fill; the source is the Open state, which holds
/// only the Background, so a stroke paints from row 1, which holds the active layer.
fn art_history() -> Box<PhotocraftApp> {
    let mut app = app(Tool::ArtHistoryBrush);
    app.run("history.setSource", json!({"state": 1})).unwrap();
    app
}

#[test]
fn a_hidden_target_layer() {
    let mut app = art_history();
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    refused(&mut app, "Could not use the art history brush because the target layer is hidden.");
    assert!(app.ui.status.is_empty() || !app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);
}

#[test]
fn lock_all_and_lock_image_pixels() {
    for lock in ["all", "pixels"] {
        let mut app = art_history();
        app.run("layer.lockLayers", json!({ lock: true })).unwrap();
        refused(&mut app, "Could not use the art history brush because the layer is locked.");
    }
}

#[test]
fn a_group_is_active() {
    let mut app = art_history();
    app.run("layer.new.group", json!({})).unwrap();
    refused(&mut app, "Could not use the art history brush because the pixels in a group cannot be edited without merging the group.");
}

#[test]
fn the_canvas_size_changed() {
    let mut app = art_history();
    app.run("image.canvasSize", json!({"width": 80, "height": 64, "anchor": "topLeft"})).unwrap();
    refused(&mut app, "Could not use the art history brush because the current canvas size does not match that of the history state.");
    assert!(app.ui.status.is_empty() || !app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);
}

#[test]
fn no_source_is_set() {
    let mut app = app(Tool::ArtHistoryBrush);
    let snap = app.run("history.newSnapshot", json!({})).unwrap()["snapshot"].clone();
    app.run("history.setSource", json!({"snapshot": snap})).unwrap();
    app.run("history.deleteSnapshot", json!({"snapshot": snap})).unwrap();
    refused(&mut app, "Could not use the art history brush because no history state has been designated as the source for painting.");
}

#[test]
fn the_source_state_lacks_the_target_layer() {
    let mut app = art_history();
    app.run("layer.new.layer", json!({})).unwrap();
    refused(&mut app, "Could not use the art history brush because the history state lacks a corresponding layer.");
}

#[test]
fn a_stroke_from_a_valid_source_paints() {
    let mut app = art_history();
    app.run("history.setSource", json!({"state": 2})).unwrap();
    app.run("edit.fill", json!({"color": "#1e1edc"})).unwrap();
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1);
}

/// Targets `layer`'s mask, as a click on the mask thumbnail does.
fn target_the_mask(app: &mut PhotocraftApp) {
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.session.active_mut().unwrap().channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::LayerMask;
}

/// #18337: a hidden layer, Lock All, or a missing source channel with the layer mask targeted opens
/// the measured Art History alert without a status-bar error.
#[test]
fn a_hidden_layer_with_its_mask_targeted_opens_the_alert() {
    let mut app = art_history();
    let id = active(&app);
    target_the_mask(&mut app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    refused(&mut app, "Could not use the art history brush because the target layer is hidden.");
    assert!(app.ui.status.is_empty() || !app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);
}

#[test]
fn lock_all_and_lacks_channel_with_the_mask_targeted_open_alerts() {
    let mut app = art_history();
    target_the_mask(&mut app);
    // Row 1 predates `layer.layerMask.revealAll`, so the source lacks the mask channel.
    refused(&mut app, "Could not use the art history brush because the history state lacks a corresponding channel.");
    assert!(app.ui.status.is_empty() || !app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);

    let mut app = art_history();
    target_the_mask(&mut app);
    app.run("history.setSource", json!({"state": steps(&app)})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    refused(&mut app, "Could not use the art history brush because the layer is locked.");
    assert!(app.ui.status.is_empty() || !app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);
}

/// #32243: in Quick Mask, a source state from before it opens the alert and leaves the Quick Mask as it was.
#[test]
fn a_quick_mask_the_source_lacks_opens_the_alert() {
    let mut app = art_history();
    app.run("select.editInQuickMaskMode", json!({})).unwrap();
    let mask = |app: &PhotocraftApp| app.session.active().unwrap().doc.quick_mask.as_ref().unwrap().surface.clone();
    let before = mask(&app);
    refused(&mut app, "Could not use the art history brush because the history state lacks a corresponding channel.");
    assert!(app.ui.status.is_empty() || !app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);
    assert_eq!(mask(&app), before);
}

/// A release-time refusal of a mask target stays in the status bar too, here the 32-bit one;
/// the same refusal on the layer's pixels is an alert.
#[test]
fn a_release_time_refusal_of_a_mask_target_keeps_the_status_bar() {
    const BITS32: &str =
        "Could not use the art history brush because it does not work with 32 bit per channel images (convert image to 8 or 16 bit per channel to edit).";
    let mut app = art_history();
    app.run("image.mode.bits32", json!({})).unwrap();
    app.run("history.setSource", json!({"state": steps(&app)})).unwrap();
    refused(&mut app, BITS32);
    target_the_mask(&mut app);
    app.run("history.setSource", json!({"state": steps(&app)})).unwrap();
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(steps(&app), before);
    assert!(app.ui.status_error && app.ui.status == BITS32, "{:?}", app.ui.status);
}

/// #18505: in a layered 16-bit RGB document a click with the tool on a hidden pixel target, Lock All
/// or an empty group shows the 16-bit alert, as `paint.artHistoryBrush` does. Lock Image Pixels
/// alone and a Grayscale document (not measured) keep today's alerts.
#[test]
fn layered_16_bit_hidden_lock_all_and_group_show_the_16_bit_alert() {
    const BITS16: &str =
        "Could not use the art history brush because it does not work with 16 bit per channel images (convert image to 8 bit per channel to edit).";
    let sixteen = || {
        let mut app = art_history();
        app.run("image.mode.bits16", json!({})).unwrap();
        app
    };
    let mut app = sixteen();
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    refused(&mut app, BITS16);

    let mut app = sixteen();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    refused(&mut app, BITS16);

    let mut app = sixteen();
    app.run("layer.new.group", json!({})).unwrap();
    refused(&mut app, BITS16);

    let mut app = sixteen();
    app.run("layer.lockLayers", json!({"pixels": true})).unwrap();
    refused(&mut app, "Could not use the art history brush because the layer is locked.");

    // Not measured: Grayscale keeps its own alert.
    let mut app = art_history();
    app.run("image.mode.grayscale", json!({})).unwrap();
    app.run("image.mode.bits16", json!({})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    refused(&mut app, "Could not use the art history brush because the layer is locked.");
}

/// A disabled mask keeps the status bar (#18337 measured enabled layer masks only), hidden or Lock All.
#[test]
fn a_disabled_mask_keeps_the_status_bar() {
    for hide in [true, false] {
        let mut app = art_history();
        let id = active(&app);
        target_the_mask(&mut app);
        app.run("layer.layerMask.enabled", json!({"layer": id, "enabled": false})).unwrap();
        app.run("history.setSource", json!({"state": steps(&app)})).unwrap();
        if hide {
            app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
        } else {
            app.run("layer.lockLayers", json!({"all": true})).unwrap();
        }
        let before = steps(&app);
        stroke(&mut app);
        assert!(alerts(&app).is_empty(), "hidden {hide}: {:?}", alerts(&app));
        assert_eq!(steps(&app), before);
        assert!(app.ui.status_error, "hidden {hide}: {:?}", app.ui.status);
    }
}
