//! The New Layer step of Layer › New Fill Layer › Gradient… (#26908): the values the step collects are parameters of
//! `layer.newFillLayer.gradient`, named as `layer.newAdjustmentLayer.*` names them.

use photocraft_doc::{BlendMode, LabelColor, Layer};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const GRADIENT: &str = "layer.newFillLayer.gradient";

/// An app with a white document and a pixel layer "Base" above the Background, targeted.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Base"})).unwrap();
    app.sync_views();
    app
}

fn layer_count(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.walk().len()
}

fn history_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn active(app: &PhotocraftApp) -> &Layer {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

/// What the five values are on the active layer.
fn props(app: &PhotocraftApp) -> (String, LabelColor, BlendMode, f32, bool) {
    let l = active(app);
    (l.name.clone(), l.label, l.blend, l.opacity, l.clipped)
}

#[test]
fn the_command_puts_the_five_values_on_the_layer_in_its_one_history_state() {
    let mut app = app();
    let history = history_len(&app);
    app.run(GRADIENT, json!({"name": "Sky", "layerColor": "blue", "mode": "Multiply", "opacity": 0.5, "clipToPrevious": true})).unwrap();
    assert_eq!(props(&app), ("Sky".to_string(), LabelColor::Blue, BlendMode::Multiply, 0.5, true));
    assert_eq!(history_len(&app), history + 1, "one history state");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("New Gradient Fill Layer"));
}

#[test]
fn without_the_values_the_layer_is_as_before() {
    let mut app = app();
    app.run(GRADIENT, json!({})).unwrap();
    let plain = props(&app);
    assert_eq!(plain, ("Gradient Fill 1".to_string(), LabelColor::None, BlendMode::Normal, 1.0, false));

    // Null values are values not given.
    app.run("edit.undo", json!({})).unwrap();
    app.run(GRADIENT, json!({"name": null, "layerColor": null, "mode": null, "opacity": null, "clipToPrevious": null})).unwrap();
    assert_eq!(props(&app), plain);
}

#[test]
fn a_bad_value_is_an_error_and_makes_nothing() {
    let mut app = app();
    let before = (layer_count(&app), history_len(&app));
    for bad in [
        json!({"name": 7}),
        json!({"layerColor": "teal"}),
        json!({"layerColor": 3}),
        json!({"mode": "Pass Through"}),
        json!({"mode": "no such mode"}),
        json!({"mode": 1}),
        json!({"opacity": 1.5}),
        json!({"opacity": -0.1}),
        json!({"opacity": "half"}),
        json!({"clipToPrevious": "yes"}),
    ] {
        assert!(app.run(GRADIENT, bad.clone()).is_err(), "{bad} is refused");
        assert_eq!((layer_count(&app), history_len(&app)), before, "{bad} makes nothing");
    }
}

/// A recorded step with the values, saved as an action file and loaded into another session, plays the same layer,
/// or the save reports the step: the values are never dropped silently.
#[test]
fn a_saved_step_keeps_the_values_or_is_reported() {
    let mut app = app();
    app.run("actions.record", json!({"name": "A"})).unwrap();
    app.run(GRADIENT, json!({"name": "Sky", "layerColor": "blue", "mode": "Multiply", "opacity": 0.5, "clipToPrevious": true})).unwrap();
    app.run("actions.stop", json!({})).unwrap();
    let made = props(&app);

    match app.run("actions.save", json!({"action": "A"})) {
        // Reported: the save names the step, and leaving it out lists it.
        Err(why) => {
            assert!(why.to_string().contains(GRADIENT), "{why}");
            let partial = app.run("actions.save", json!({"action": "A", "skipUnsupported": true})).unwrap();
            assert_ne!(partial["skipped"], json!([]), "{partial}");
        }
        // Kept: the saved step plays the same layer in another session.
        Ok(saved) => {
            let mut other = self::app();
            other.run("actions.load", json!({"data": saved["data"]})).unwrap();
            let played: Value = other.run("actions.play", json!({"action": "A"})).unwrap();
            assert!(played.get("failed").is_none(), "{played}");
            assert_eq!(props(&other), made);
        }
    }
}
