//! #17708: the Eraser's Lock All refusal on a pixel layer's mask is a modal alert.

use serde_json::json;

use super::brush_refusal_alert_tests::{alerts, app, refused, steps, stroke};
use super::*;

const MESSAGE: &str = "Could not use the eraser because the layer is locked.";

fn masked() -> Box<PhotocraftApp> {
    let mut app = app(Tool::Eraser);
    app.background_jobs = false;
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target.layerMask", json!({})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000", "background": "#00c800"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 13, "hardness": 1.0, "opacity": 1.0, "flow": 1.0}})).unwrap();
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
    let mut app = masked();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    let original = mask(&app).clone();
    // In every mode, and a new attempt has an alert of its own.
    for mode in ["brush", "pencil", "block"] {
        app.ui.tool_options.eraser_mode = mode.into();
        refused(&mut app, MESSAGE);
        assert_eq!(mask(&app), &original, "no mask pixels changed");
    }
}

#[test]
fn partial_locks_still_allow_erasing_the_mask() {
    // Transparency alone, then Lock Image Pixels with Lock Position: setting `pixels` clears `transparency`, so the
    // transparency lock needs a layer of its own. A second stroke over the same pixels would not change the mask, so
    // each case starts from a fresh one.
    for locks in [json!({"transparency": true}), json!({"pixels": true, "position": true})] {
        let mut app = masked();
        app.run("layer.lockLayers", locks.clone()).unwrap();
        let original = mask(&app).clone();
        let history = steps(&app);
        stroke(&mut app);
        assert!(alerts(&app).is_empty(), "{locks}: {:?}", alerts(&app));
        assert!(mask(&app) != &original, "{locks}: the mask was written");
        assert_eq!(steps(&app), history + 1, "{locks}: one Eraser state");
    }
}

#[test]
fn other_eraser_targets_keep_their_current_alert_paths() {
    let mut adjustment = masked();
    adjustment.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    adjustment.run("channel.target.layerMask", json!({})).unwrap();
    adjustment.run("layer.lockLayers", json!({"all": true})).unwrap();
    let original = mask(&adjustment).clone();
    let history = steps(&adjustment);
    stroke(&mut adjustment);
    assert!(alerts(&adjustment).is_empty(), "the unmeasured adjustment-mask case keeps its presentation");
    assert_eq!(mask(&adjustment), &original);
    assert_eq!(steps(&adjustment), history);

    let mut hidden = masked();
    hidden.run("layer.setProps", json!({"visible": false})).unwrap();
    hidden.run("layer.lockLayers", json!({"all": true})).unwrap();
    let original = mask(&hidden).clone();
    let history = steps(&hidden);
    stroke(&mut hidden);
    assert!(alerts(&hidden).is_empty(), "the hidden-target case keeps its presentation");
    assert_eq!(mask(&hidden), &original);
    assert_eq!(steps(&hidden), history);

    // A hidden alpha channel on a masked layer with Lock All gets the hidden-channel alert, not the Lock All one.
    let mut channel = masked();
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
