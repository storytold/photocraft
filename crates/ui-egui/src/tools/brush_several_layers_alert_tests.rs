//! #31937: a Brush press with more than one layer selected opens the reference application's alert with OK, paints on
//! none of them and adds no History step. One selected layer, and an alpha channel as the target, paint as before.

use serde_json::json;

use super::Tool;
use super::brush_refusal_alert_tests::{active, alerts, app, refused, steps, stroke};
use crate::PhotocraftApp;

const ALERT: &str = "Could not use the brush tool because more than one layer is selected.";

/// Adds an empty layer and selects it together with the layer that was active, which stays the active one.
fn select_two(app: &mut PhotocraftApp) -> [u64; 2] {
    let first = active(app);
    app.run("layer.new.layer", json!({})).unwrap();
    let second = active(app);
    app.run("layer.select", json!({"layers": [second, first]})).unwrap();
    app.sync_views();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
    [first, second]
}

#[test]
fn two_layers_selected_refuse_the_press_until_one_is_selected() {
    let mut app = app(Tool::Brush);
    let [first, second] = select_two(&mut app);
    let pixels = |app: &PhotocraftApp| {
        let doc = &app.session.active().unwrap().doc;
        [first, second].map(|id| doc.layer(photocraft_doc::LayerId(id)).unwrap().surface().unwrap().read_region(doc.bounds()))
    };
    let before = pixels(&app);

    refused(&mut app, ALERT);
    assert!(pixels(&app) == before, "neither layer is painted");

    app.run("layer.select", json!({"layer": second})).unwrap();
    app.sync_views();
    let history = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(steps(&app), history + 1, "one layer paints");
    let after = pixels(&app);
    assert!(after[0] == before[0] && after[1] != before[1], "only the selected layer is painted");
}

/// The active layer's kind or state does not change the message, and the rasterize question does not open instead.
#[test]
fn the_alert_comes_before_the_active_layers_own_refusals() {
    for (command, params) in [
        ("layer.smartObjects.convertToSmartObject", json!({})),
        ("layer.new.group", json!({})),
        ("layer.newAdjustmentLayer.invert", json!({})),
        ("layer.layerMask.revealAll", json!({})),
        ("layer.lockLayers", json!({"all": true})),
        ("layer.hideLayers", json!({})),
    ] {
        let mut app = app(Tool::Brush);
        app.run(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
        select_two(&mut app);
        refused(&mut app, ALERT);
    }
}

#[test]
fn a_targeted_alpha_channel_still_paints() {
    let mut app = app(Tool::Brush);
    select_two(&mut app);
    app.run("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    app.run("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    app.sync_views();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2, "the layers stay selected");
    let history = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(steps(&app), history + 1, "the channel is painted");
}
