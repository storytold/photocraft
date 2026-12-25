//! #12581: when the Spot Healing Brush can't heal (a hidden target layer, Lock All, a group's
//! pixels), a press opens the reference application's alert with OK and changes nothing. On a hidden
//! empty pixel layer with Sample All Layers off the press does nothing and says nothing. Lock
//! transparent pixels is no refusal.

use serde_json::json;

use super::brush_refusal_alert_tests::{alerts, app, steps, stroke};
use super::*;

#[test]
fn a_hidden_empty_layer_with_sample_all_layers_off_does_nothing_quietly() {
    let mut app = app(Tool::SpotHealing);
    app.ui.tool_options.sample_all.spot_healing = false;
    let empty = app.run("layer.new.layer", json!({"name": "Empty"})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.setProps", json!({"layer": empty, "visible": false})).unwrap();
    app.sync_views();
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "no alert: {:?}", alerts(&app));
    assert_eq!(steps(&app), before, "no History step");
    assert!(app.ui.status.is_empty() || !app.ui.status_error, "no status-bar error: {:?}", app.ui.status);
}
