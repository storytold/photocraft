//! #26717: variable names follow the name rules. A name starts with a letter,
//! an underscore or a colon and holds only letters, digits, period, hyphen, underscore and colon;
//! it is not empty; it is cut to 255 characters; and a variable of another type can't share it.
//! A refused define leaves the document's variables unchanged.

use super::*;
use photocraft_doc::Layer;

fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    let ids = s
        .edit("setup", |doc, _| {
            let fmt = doc.pixel_format();
            let (a, b) = (Layer::raster("a", fmt), Layer::raster("b", fmt));
            let ids = (a.id, b.id);
            doc.layers.push(a);
            doc.layers.push(b);
            Ok(ids)
        })
        .unwrap();
    (s, ids.0, ids.1)
}

fn names(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.variables.defs.iter().map(|d| d.name.clone()).collect()
}

fn define(s: &mut Session, defs: Value) -> Result<Value> {
    s.execute("image.variables.define", json!({ "defs": defs }))
}

#[test]
fn valid_names_are_kept_unchanged() {
    for name in ["_x", ":x", "x", "a.b-c_d:e", "Ä", "Ärger1"] {
        let (mut s, a, _) = session();
        define(&mut s, json!([{"name": name, "layer": a.0, "type": "visibility"}])).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(names(&s), [name]);
    }
}

#[test]
fn invalid_names_are_refused_with_the_name_rules_message() {
    for name in ["1abc", ".a", "-a", "a b", "a$b"] {
        let (mut s, a, b) = session();
        define(&mut s, json!([{"name": "kept", "layer": b.0, "type": "visibility"}])).unwrap();
        let err = define(&mut s, json!([{"name": name, "layer": a.0, "type": "visibility"}])).unwrap_err().to_string();
        assert!(err.contains(INVALID_NAME), "{name}: {err}");
        assert_eq!(names(&s), ["kept"], "{name}: the variables are unchanged");
    }
}

#[test]
fn an_empty_name_is_refused() {
    let (mut s, a, _) = session();
    let err = define(&mut s, json!([{"name": "", "layer": a.0, "type": "visibility"}])).unwrap_err().to_string();
    assert!(err.contains(EMPTY_NAME), "{err}");
    assert!(names(&s).is_empty());
}

#[test]
fn a_long_name_is_cut_to_255_characters() {
    let (mut s, a, _) = session();
    // Two-byte characters: the cut counts characters, not bytes.
    let long: String = std::iter::repeat_n('Ä', 300).collect();
    define(&mut s, json!([{"name": long, "layer": a.0, "type": "visibility"}])).unwrap();
    let kept = &names(&s)[0];
    assert_eq!(kept.chars().count(), 255);
    assert!(long.starts_with(kept.as_str()));
}

#[test]
fn data_set_values_under_a_long_name_are_stored_under_the_cut_name() {
    let (mut s, a, _) = session();
    let long: String = std::iter::repeat_n('Ä', 300).collect();
    let cut: String = long.chars().take(MAX_NAME_CHARS).collect();
    let unknown: String = std::iter::repeat_n('Ö', 300).collect();
    let variables = |s: &Session| s.active().unwrap().doc.variables.clone();
    let stored = |s: &Session| -> Vec<String> { variables(s).data_sets[0].values.iter().map(|v| v.variable.clone()).collect() };

    // Both pages in one Define.
    s.execute(
        "image.variables.define",
        json!({
            "defs": [{"name": long, "layer": a.0, "type": "visibility"}],
            "dataSets": [{"name": "Set 1", "values": [
                {"variable": long, "kind": "visibility", "value": false},
                {"variable": unknown, "kind": "visibility", "value": true},
            ]}],
        }),
    )
    .unwrap();
    assert_eq!(names(&s), std::slice::from_ref(&cut));
    assert_eq!(stored(&s), [cut.clone(), unknown.clone()], "the variable's value matches it; an unknown name stays as sent");
    assert_eq!(variables(&s).data_sets[0].get(&cut), Some(&VarValue::Visibility(false)));

    // The data sets on their own, after the Define.
    s.execute(
        "image.variables.dataSets",
        json!({"dataSets": [{"name": "Set 2", "values": [
            {"variable": long, "kind": "visibility", "value": true},
            {"variable": unknown, "kind": "visibility", "value": false},
        ]}]}),
    )
    .unwrap();
    assert_eq!(stored(&s), [cut.clone(), unknown]);
    assert_eq!(variables(&s).data_sets[0].get(&cut), Some(&VarValue::Visibility(true)));
}

#[test]
fn a_name_used_by_another_type_is_refused() {
    let (mut s, a, b) = session();
    let err = define(
        &mut s,
        json!([
            {"name": "PixelVariable1", "layer": a.0, "type": "pixelReplacement"},
            {"name": "PixelVariable1", "layer": b.0, "type": "visibility"},
        ]),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains(&different_type("PixelVariable1")), "{err}");
    assert_eq!(different_type("PixelVariable1"), "Another variable of a different type is already called \u{201c}PixelVariable1\u{201d}.");
    assert!(names(&s).is_empty());
}

#[test]
fn the_same_type_on_another_layer_keeps_todays_refusal() {
    let (mut s, a, b) = session();
    let err =
        define(&mut s, json!([{"name": "v", "layer": a.0, "type": "visibility"}, {"name": "v", "layer": b.0, "type": "visibility"}])).unwrap_err().to_string();
    assert!(err.contains("duplicate variable `v`"), "{err}");
}
