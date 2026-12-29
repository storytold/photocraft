use craft::ui::patterns::form_dialogs::HostedParamDialog;

use super::*;
use crate::smart_filter_dialog::tests::{confirm, newest, open_count, set};

/// A document with a filled pixel layer under a Gaussian Blur filter layer, wrapped in an app that
/// renders on the calling thread.
fn app() -> (Box<PhotocraftApp>, LayerId) {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 32, "height": 48})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#e09040"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    let made = s.execute("layer.newFilterLayer.blur.gaussianBlur", json!({"radius": 3})).unwrap();
    let layer = LayerId(made["layer"].as_u64().unwrap());
    let mut app = PhotocraftApp::new(s, Default::default());
    app.background_jobs = false;
    (app, layer)
}

/// The filter layer's stored radius.
fn radius(app: &PhotocraftApp, layer: LayerId) -> Option<f64> {
    match &app.session.active().unwrap().doc.layer(layer).unwrap().content {
        LayerContent::Filter(f) => f.params["radius"].as_f64(),
        _ => None,
    }
}

/// #11408: the editor opens on the layer's own parameters, and OK changes that layer in one history
/// step instead of adding a filter layer or filtering pixels.
#[test]
fn the_editor_opens_on_the_layers_parameters_and_ok_sets_them_in_one_step() {
    let (mut app, layer) = app();
    let stored = radius(&app, layer);
    let layers = app.session.active().unwrap().doc.layers.len();
    let steps = app.session.active().unwrap().history.past_len();
    open(&mut app, layer).unwrap();
    assert_eq!(open_count(&app), 1);
    let id = newest(&app);
    let shown = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("a hosted dialog").fields().number("radius");
    assert_eq!(shown, stored, "the dialog shows the layer's radius, not the dialog's last values");
    set(&mut app, id, "radius", json!(12));
    confirm(&mut app, id);
    assert_eq!(open_count(&app), 0);
    let edited = radius(&app, layer);
    assert!(edited.is_some_and(|r| r > stored.unwrap_or(0.0)), "{edited:?}");
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers, "OK added no layer");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(radius(&app, layer), stored);
}

/// A target names its document and layer: one for another document, or a layer that is gone,
/// runs nothing.
#[test]
fn a_stale_target_is_refused() {
    let (app, layer) = app();
    let doc = app.session.active().unwrap().doc.id.0;
    assert!(params_command(&app, &json!({"doc": doc, "filterLayer": layer.0}), json!({"radius": 2})).is_ok());
    assert!(params_command(&app, &json!({"doc": doc + 1, "filterLayer": layer.0}), json!({"radius": 2})).is_err());
    assert!(params_command(&app, &json!({"doc": doc, "filterLayer": layer.0 + 1000}), json!({"radius": 2})).is_err());
}

/// A document with a filter layer previews at full resolution: the proxy would shrink the pixels
/// beneath the layer but not its filter's radius. Without the filter layer the same document
/// previews reduced.
#[test]
fn a_document_with_a_filter_layer_previews_at_full_resolution() {
    let (mut app, layer) = app();
    app.preview_test_area_multiplier = 10_000;
    let doc = app.session.active().unwrap().doc.clone();
    assert_eq!(crate::proxy::app_factor(&app, &doc), 1);
    let mut plain = (*doc).clone();
    plain.remove(layer);
    assert!(crate::proxy::app_factor(&app, &plain) > 1);
}

/// A New Filter Layer dialog plans its preview by the filter it adds: Add Noise's per-pixel grain
/// and a small Minimum radius need full resolution there as in the filter's own dialog, and editing
/// a filter layer's nested parameters is never reduced.
#[test]
fn new_filter_layer_previews_follow_the_filters_rules() {
    use crate::filter_dialog::preview_factor;
    let noise = json!({"amount": 10});
    assert_eq!(preview_factor("layer.newFilterLayer.noise.addNoise", &noise, 4), preview_factor("filter.noise.addNoise", &noise, 4));
    assert_eq!(preview_factor("layer.newFilterLayer.noise.addNoise", &noise, 4), 1);
    let small = json!({"radius": 1.5});
    assert_eq!(preview_factor("layer.newFilterLayer.other.minimum", &small, 4), preview_factor("filter.other.minimum", &small, 4));
    assert_eq!(preview_factor(photocraft_engine::filter_layer::SET, &json!({"layer": 1, "params": {"radius": 20}}), 4), 1);
}
