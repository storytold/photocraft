//! OpenType features and variation axes in their object form are stored in text styles (#28090).

use photocraft_doc::LayerId;
use photocraft_doc::text::FontFeature;
use serde_json::{Value, json};

use super::text_of;
use crate::Session;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100, "background": "transparent"})).unwrap();
    s
}

fn first_style(s: &mut Session, list: &str) -> Value {
    s.execute(list, json!({})).unwrap()["styles"][1].clone()
}

#[test]
fn object_form_features_and_variations_are_stored() {
    for (kind, resolved) in [("type.characterStyle", "/resolved"), ("type.paragraphStyle", "/resolved/character")] {
        let mut s = session();
        let new = format!("{kind}.new");
        let set = format!("{kind}.set");
        let list = format!("{kind}.list");
        let id = s.execute(&new, json!({"fromSelection": false})).unwrap()["id"].as_u64().unwrap();
        s.execute(&set, json!({"id": id, "attrs": {"features": [["frac", 1]], "variations": [["wght", 650.0]]}})).unwrap();
        let listed = first_style(&mut s, &list).pointer(resolved).unwrap().clone();

        for attrs in [
            json!({"features": {"frac": 1}, "variations": {"wght": 650}}),
            json!({"features": {"frac": 1}, "variations": {"wght": 650}, "size": 36, "underline": false, "leading": "auto"}),
        ] {
            s.execute(&set, json!({"id": id, "replace": true, "attrs": attrs})).unwrap();
            let stored = first_style(&mut s, &list).pointer(resolved).unwrap().clone();
            assert_eq!(stored["features"], listed["features"], "{kind} {attrs}");
            assert_eq!(stored["variations"], listed["variations"], "{kind} {attrs}");
        }

        let mut s = session();
        s.execute(&new, json!({"fromSelection": false, "attrs": {"features": {"frac": 1}}})).unwrap();
        assert_eq!(first_style(&mut s, &list).pointer(resolved).unwrap()["features"], listed["features"], "{new}");
    }
}

#[test]
fn an_unusable_attribute_is_named_and_nothing_changes() {
    let mut s = session();
    let id = s.execute("type.characterStyle.new", json!({"fromSelection": false, "attrs": {"size": 20}})).unwrap()["id"].as_u64().unwrap();
    let before = first_style(&mut s, "type.characterStyle.list");
    let states = s.active().unwrap().history.entries().len();
    for (key, value) in [
        ("nonsense", json!(1)),
        ("features", json!(5)),
        ("features", json!({"frac": "bad"})),
        ("features", json!({"frac": 70000})),
        ("features", json!({"frac": -1})),
        ("variations", json!({"wght": "bold"})),
        ("underline", json!("yes")),
    ] {
        let mut attrs = json!({"size": 36});
        attrs[key] = value;
        let error = s.execute("type.characterStyle.set", json!({"id": id, "attrs": attrs})).unwrap_err();
        assert!(error.to_string().contains(key), "{error}");
        assert_eq!(first_style(&mut s, "type.characterStyle.list"), before);
        assert_eq!(s.active().unwrap().history.entries().len(), states, "{key}");
    }
}

#[test]
fn features_reach_the_layers_using_the_style_and_keep_overrides() {
    let mut s = session();
    let style = s.execute("type.characterStyle.new", json!({"fromSelection": false})).unwrap()["id"].as_u64().unwrap();
    let mut layers = Vec::new();
    for y in [20, 60] {
        let layer = s.execute("type.create", json!({"x": 10, "y": y, "text": "1/2", "size": 12})).unwrap()["layer"].as_u64().unwrap();
        s.execute("type.characterStyle.apply", json!({"id": style, "layer": layer})).unwrap();
        layers.push(layer);
    }
    s.execute("type.setStyle", json!({"layer": layers[1], "features": {"ss01": 1}})).unwrap();

    s.execute("type.characterStyle.set", json!({"id": style, "attrs": {"features": {"frac": 1}}})).unwrap();
    for (layer, tag) in [(layers[0], "frac"), (layers[1], "ss01")] {
        let text = text_of(&s.active().unwrap().doc, LayerId(layer)).unwrap();
        assert_eq!(text.char_runs()[0].style.features, [FontFeature { tag: tag.into(), value: 1 }]);
    }
}

#[test]
fn a_refused_style_call_leaves_a_floating_selection_floating() {
    let mut s = session();
    // An empty layer's pixels cannot float (#27188); its mask can.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1, "target": "mask"})).unwrap();
    let states = s.active().unwrap().history.entries().len();
    for cmd in ["type.characterStyle.new", "type.paragraphStyle.new"] {
        let error = s.execute(cmd, json!({"fromSelection": false, "attrs": {"size": 36, "nonsense": 1}})).unwrap_err();
        assert!(error.to_string().contains("nonsense"), "{error}");
        let st = s.active().unwrap();
        assert!(photocraft_engine_core::float_cmds::floating(st).is_some(), "{cmd}: the piece still floats");
        assert_eq!(st.history.entries().len(), states, "{cmd}: no History step");
    }
}
