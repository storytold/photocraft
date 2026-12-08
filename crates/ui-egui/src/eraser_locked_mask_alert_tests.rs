//! #17708: the Eraser's Lock All refusal on a pixel layer's mask is a modal alert.

use serde_json::json;

use super::brush_refusal_alert_tests::{alerts, app, steps, stroke};
use super::*;

const MESSAGE: &str = "Could not use the eraser because the layer is locked.";

fn masked(mode: &str) -> Box<PhotocraftApp> {
    let mut app = app(Tool::Eraser);
    app.background_jobs = false;
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target.layerMask", json!({})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000", "background": "#00c800"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 13, "hardness": 1.0, "opacity": 1.0, "flow": 1.0}})).unwrap();
    app.ui.tool_options.eraser_mode = mode.into();
    app.sync_views();
    assert_eq!(crate::canvas::paint_target(&app), json!("mask"));
    app
}

fn mask(app: &PhotocraftApp) -> &photocraft_raster::Surface {
    let st = app.session.active().unwrap();
    &st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface
}

#[test]
fn lock_all_shows_one_alert_and_keeps_the_mask_and_history() {
    for mode in ["brush", "pencil", "block"] {
        let mut app = masked(mode);
        app.run("layer.lockLayers", json!({"all": true})).unwrap();
        let original = mask(&app).clone();
        let history = steps(&app);
        stroke(&mut app);
        assert_eq!(alerts(&app), [MESSAGE], "{mode}: one modal alert for the attempt");
        assert_eq!(mask(&app), &original, "{mode}: no mask pixels changed");
        assert_eq!(steps(&app), history, "{mode}: no History state");
        let dialogs = app.framework.dialogs.open_dialogs();
        assert_eq!(dialogs.len(), 1);
        let id = dialogs[0].id;
        let ctx = app.ctx().clone();
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        assert!(alerts(&app).is_empty(), "OK closes the modal alert");
        stroke(&mut app);
        assert_eq!(alerts(&app), [MESSAGE], "{mode}: a new attempt has one alert");
        assert_eq!(mask(&app), &original);
        assert_eq!(steps(&app), history);
    }
}

#[test]
fn partial_locks_still_allow_erasing_the_mask() {
    for mode in ["brush", "pencil", "block"] {
        for lock in ["transparency", "pixels", "position"] {
            let mut app = masked(mode);
            app.run("layer.lockLayers", json!({(lock): true})).unwrap();
            let original = mask(&app).clone();
            let history = steps(&app);
            stroke(&mut app);
            assert!(alerts(&app).is_empty(), "{mode}, {lock}: {:?}", alerts(&app));
            assert!(mask(&app) != &original, "{mode}, {lock}: the mask was written");
            assert_eq!(steps(&app), history + 1, "{mode}, {lock}: one Eraser state");
        }
    }
}

#[test]
fn the_layers_panel_mask_target_gets_the_same_refusal() {
    let mut app = masked("brush");
    app.run("channel.target.composite", json!({})).unwrap();
    app.ui.mask_target = true;
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    assert_eq!(crate::canvas::paint_target(&app), json!("mask"));
    stroke(&mut app);
    assert_eq!(alerts(&app), [MESSAGE]);
}

#[test]
fn other_eraser_targets_keep_their_current_alert_paths() {
    let mut pixels = app(Tool::Eraser);
    pixels.run("layer.lockLayers", json!({"all": true})).unwrap();
    let history = steps(&pixels);
    stroke(&mut pixels);
    assert!(alerts(&pixels).is_empty(), "the pixel-target refusal keeps its current presentation");
    assert_eq!(steps(&pixels), history);

    let mut adjustment = masked("brush");
    adjustment.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    adjustment.run("channel.target.layerMask", json!({})).unwrap();
    adjustment.run("layer.lockLayers", json!({"all": true})).unwrap();
    let original = mask(&adjustment).clone();
    let history = steps(&adjustment);
    stroke(&mut adjustment);
    assert!(alerts(&adjustment).is_empty(), "the unmeasured adjustment-mask case keeps its presentation");
    assert_eq!(mask(&adjustment), &original);
    assert_eq!(steps(&adjustment), history);

    let mut hidden = masked("brush");
    hidden.run("layer.setProps", json!({"visible": false})).unwrap();
    hidden.run("layer.lockLayers", json!({"all": true})).unwrap();
    let original = mask(&hidden).clone();
    let history = steps(&hidden);
    stroke(&mut hidden);
    assert!(alerts(&hidden).is_empty(), "the hidden-target case keeps its presentation");
    assert_eq!(mask(&hidden), &original);
    assert_eq!(steps(&hidden), history);

    // A hidden alpha channel on a masked layer with Lock All gets the hidden-channel alert, not the Lock All one.
    let mut channel = masked("brush");
    channel.run("layer.lockLayers", json!({"all": true})).unwrap();
    channel.run("channel.new", json!({"name": "Alpha 1", "fill": "black"})).unwrap();
    channel.run("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    channel.run("channel.setVisible", json!({"channel": "Alpha 1", "visible": false})).unwrap();
    channel.run("channel.setVisible", json!({"channel": "composite", "visible": true})).unwrap();
    channel.sync_views();
    let original = mask(&channel).clone();
    let history = steps(&channel);
    stroke(&mut channel);
    assert_eq!(alerts(&channel), [photocraft_engine::hidden_target::ERASER_ALPHA_HIDDEN]);
    assert_eq!(mask(&channel), &original);
    assert_eq!(steps(&channel), history);
}
