//! #14932: a new Inner Shadow opens from the last successful OK, including after a restart.

use craft::imaging::layer_style::{EffectKind, StyleValue};
use craft::ui::runtime::memory::{saved_value, set_saved_value};
use serde_json::{Value, json};

use super::tests::{app_with_layer, cancel, defaults, draft, edit, first_of, ok};
use super::{DialogId, last_committed_key, open, reset_to_default};
use crate::PhotocraftApp;

const KIND: EffectKind = EffectKind::InnerShadow;
const KEYS: [&str; 4] = ["opacity", "distance", "choke", "size"];

fn open_shadow(app: &mut PhotocraftApp) -> DialogId {
    open(app, Some(KIND.key())).unwrap()
}

fn values(app: &PhotocraftApp, id: DialogId) -> [Option<f64>; 4] {
    let shadow = first_of(app, id, KIND);
    let params = &draft(app, id).style.effect(shadow).unwrap().params;
    KEYS.map(|key| params.number(key))
}

fn set_values(app: &mut PhotocraftApp, id: DialogId, values: [f64; 4]) {
    let shadow = first_of(app, id, KIND);
    edit(app, id, |d| {
        for (key, value) in KEYS.into_iter().zip(values) {
            d.set_param(shadow, key, StyleValue::Number(value));
        }
    });
}

#[test]
fn a_new_inner_shadow_recalls_confirmed_values_and_uses_the_new_documents_light() {
    let mut app = app_with_layer(48);
    let id = open_shadow(&mut app);
    let factory = values(&app, id);
    set_values(&mut app, id, [50.0, 10.0, 20.0, 15.0]);
    let confirmed = values(&app, id);
    assert_ne!(factory, confirmed);
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);

    app.run("file.new", json!({"width": 48, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.layerStyle.globalLight", json!({"angle": 30.0})).unwrap();
    let id = open_shadow(&mut app);
    let shadow = first_of(&app, id, KIND);
    assert_eq!(values(&app, id), confirmed);
    let params = &draft(&app, id).style.effect(shadow).unwrap().params;
    assert_eq!(params.number("angle"), Some(30.0), "the new document supplies the shared angle");
    set_values(&mut app, id, [90.0, 5.0, 30.0, 10.0]);
    cancel(&mut app, id);

    let id = open_shadow(&mut app);
    assert_eq!(values(&app, id), confirmed, "Cancel preserves the last OK");
    let shadow = first_of(&app, id, KIND);
    reset_to_default(&mut app, id, shadow);
    assert_eq!(values(&app, id), factory, "Reset restores every remembered field");
}

#[test]
fn the_saved_inner_shadow_values_seed_a_fresh_app_but_reset_uses_the_user_default() {
    let mut app = app_with_layer(48);
    app.run("layer.layerStyle.makeDefault", json!({"kind": "innerShadow", "params": {"opacity": 25.0}})).unwrap();
    let id = open_shadow(&mut app);
    set_values(&mut app, id, [42.0, 11.0, 13.0, 17.0]);
    let confirmed = values(&app, id);
    ok(&mut app, id);
    let key = last_committed_key(KIND);
    let stored = saved_value::<Option<Value>>(app.ctx(), &key);
    assert!(stored.is_some(), "the last confirmed settings are in persistent memory");

    let mut restarted = app_with_layer(48);
    restarted.run("layer.layerStyle.makeDefault", json!({"kind": "innerShadow", "params": {"opacity": 25.0}})).unwrap();
    set_saved_value(restarted.ctx(), &key, stored);
    let id = open_shadow(&mut restarted);
    assert_eq!(values(&restarted, id), confirmed, "a fresh app reads the saved settings");
    let shadow = first_of(&restarted, id, KIND);
    reset_to_default(&mut restarted, id, shadow);
    let factory = defaults(KIND);
    let expected = KEYS.map(|key| if key == "opacity" { Some(25.0) } else { factory.number(key) });
    assert_eq!(values(&restarted, id), expected, "the partial saved default overlays the factory values");
}
