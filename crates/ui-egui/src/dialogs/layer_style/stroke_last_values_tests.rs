//! #25702: new Stroke instances recall the last successful confirmation for this app session.

use craft::imaging::layer_style::{EffectKind, StyleValue};
use craft::theme::Srgba;
use egui_kittest::kittest::Queryable as _;
use serde_json::{Value, json};

use super::tests::{app_with_layer, cancel, draft, edit, first_of, harness, ok};
use super::{DialogId, open, style_params_json};
use crate::PhotocraftApp;

fn stroke_values(app: &PhotocraftApp, id: DialogId) -> Value {
    let stroke = first_of(app, id, EffectKind::Stroke);
    style_params_json(&draft(app, id).style.effect(stroke).unwrap().params)
}

fn open_stroke(app: &mut PhotocraftApp) -> DialogId {
    open(app, Some(EffectKind::Stroke.key())).unwrap()
}

#[test]
fn a_new_stroke_recalls_confirmed_values_until_the_app_restarts() {
    let mut app = app_with_layer(48);
    let id = open_stroke(&mut app);
    let factory = stroke_values(&app, id);
    let stroke = first_of(&app, id, EffectKind::Stroke);
    edit(&mut app, id, |d| {
        d.set_param(stroke, "size", StyleValue::Number(10.0));
        d.set_param(stroke, "position", StyleValue::Text("outside".into()));
        d.set_param(stroke, "color", StyleValue::Color(Srgba::from_rgb_array([0.0, 0.0, 1.0])));
    });
    let confirmed = stroke_values(&app, id);
    assert_ne!(factory, confirmed);
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    app.run("layer.layerStyle.clear", json!({})).unwrap();

    let id = open_stroke(&mut app);
    for key in ["size", "position", "color"] {
        assert_eq!(stroke_values(&app, id)[key], confirmed[key], "{key} follows the last OK");
    }
    let stroke = first_of(&app, id, EffectKind::Stroke);
    edit(&mut app, id, |d| {
        d.set_param(stroke, "size", StyleValue::Number(3.0));
        d.set_param(stroke, "position", StyleValue::Text("inside".into()));
    });
    cancel(&mut app, id);

    let id = open_stroke(&mut app);
    for key in ["size", "position", "color"] {
        assert_eq!(stroke_values(&app, id)[key], confirmed[key], "Cancel leaves {key} unchanged");
    }
    let mut h = harness(app);
    h.get_by_label("Reset to Default").click();
    h.run_steps(3);
    for key in ["size", "position", "color"] {
        assert_eq!(stroke_values(h.state(), id)[key], factory[key], "Reset restores {key}");
    }

    let mut restarted = app_with_layer(48);
    let id = open_stroke(&mut restarted);
    assert_eq!(stroke_values(&restarted, id), factory, "a fresh app starts from its defaults");
}

#[test]
fn a_saved_partial_stroke_default_replaces_remembered_fields_on_reset() {
    let mut app = app_with_layer(48);
    let id = open_stroke(&mut app);
    let factory = stroke_values(&app, id);
    cancel(&mut app, id);
    app.run("layer.layerStyle.makeDefault", json!({"kind": "stroke", "params": {"size": 7.0}})).unwrap();
    let id = open_stroke(&mut app);
    let stroke = first_of(&app, id, EffectKind::Stroke);
    edit(&mut app, id, |d| {
        d.set_param(stroke, "size", StyleValue::Number(12.0));
        d.set_param(stroke, "position", StyleValue::Text("outside".into()));
        d.set_param(stroke, "color", StyleValue::Color(Srgba::from_rgb_array([1.0, 0.0, 0.0])));
    });
    ok(&mut app, id);
    app.run("layer.layerStyle.clear", json!({})).unwrap();

    let id = open_stroke(&mut app);
    assert_ne!(stroke_values(&app, id)["position"], factory["position"], "the page starts from the last confirmation");
    let mut h = harness(app);
    h.get_by_label("Reset to Default").click();
    h.run_steps(3);
    let after = stroke_values(h.state(), id);
    assert_eq!(after["size"], json!(7.0));
    for key in ["position", "color"] {
        assert_eq!(after[key], factory[key], "a partial saved default restores the factory {key}");
    }
}

#[test]
fn a_gradient_stroke_recalls_its_fill_type_and_gradient_rows() {
    let mut app = app_with_layer(48);
    let id = open_stroke(&mut app);
    let stroke = first_of(&app, id, EffectKind::Stroke);
    edit(&mut app, id, |d| {
        d.set_param(stroke, "fillType", StyleValue::Text("gradient".into()));
        d.set_param(stroke, "angle", StyleValue::Number(37.0));
        d.set_param(stroke, "reverse", StyleValue::Bool(true));
        d.set_param(stroke, "style", StyleValue::Text("radial".into()));
    });
    let confirmed = stroke_values(&app, id);
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    app.run("file.new", json!({"width": 48, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let id = open_stroke(&mut app);
    let new = stroke_values(&app, id);
    for key in ["fillType", "angle", "reverse", "style", "stops"] {
        assert_eq!(new[key], confirmed[key], "a new gradient stroke recalls {key}");
    }
}
