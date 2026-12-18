//! #19711: Free Transform on a Solid Color or Pattern fill layer (reveal-all mask, no selection) has no bounds to
//! transform; it opens an alert with OK and still refuses, with no box and no History step. A Gradient fill layer,
//! not measured, keeps today's quiet refusal.

use serde_json::{Value, json};

use crate::PhotocraftApp;

const NO_BOUNDS: &str = "Could not use Free Transform because the layer has no bounds to transform.";

/// A 64 × 64 document whose active layer is the fill layer `command` makes.
fn app(command: &str, params: Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run(command, params).unwrap();
    app.sync_views();
    app
}

/// The messages of the open alerts.
fn alerts(app: &PhotocraftApp) -> Vec<String> {
    app.framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn free_transform(app: &mut PhotocraftApp) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "edit.freeTransform", json!({}))
}

fn refused_with_alert(mut app: Box<PhotocraftApp>) {
    let before = steps(&app);
    let result = free_transform(&mut app);
    assert!(result.is_err(), "still a refusal for automation: {result:?}");
    assert_eq!(alerts(&app), [NO_BOUNDS], "the alert, once");
    assert!(app.ui.transform.is_none(), "no transform box");
    assert_eq!(steps(&app), before, "no History step");
    let id = app.framework.dialogs.open_dialogs().first().map(|d| d.id).unwrap();
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert!(alerts(&app).is_empty(), "OK closes the alert");
}

#[test]
fn a_solid_color_fill_layer_alerts() {
    refused_with_alert(app("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})));
}

#[test]
fn a_pattern_fill_layer_alerts() {
    refused_with_alert(app("layer.newFillLayer.pattern", json!({})));
}

#[test]
fn a_gradient_fill_layer_keeps_todays_behaviour() {
    let mut app = app("layer.newFillLayer.gradient", json!({}));
    let _ = free_transform(&mut app);
    assert!(alerts(&app).is_empty(), "no alert: {:?}", alerts(&app));
}
