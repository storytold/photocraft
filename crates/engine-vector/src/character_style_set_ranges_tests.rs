//! Character and paragraph style commands refuse out-of-range metrics (#28057).

use super::*;
use serde_json::json;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    s
}

fn stored(s: &Session) -> (TextStyles, usize) {
    let st = s.active().unwrap();
    (st.doc.text_styles.clone(), st.history.entries().len())
}

#[test]
fn values_outside_the_ranges_are_errors_that_change_nothing() {
    let mut s = session();
    let c = s.execute("type.characterStyle.new", json!({"name": "C"})).unwrap()["id"].clone();
    let p = s.execute("type.paragraphStyle.new", json!({"name": "P"})).unwrap()["id"].clone();
    let before = stored(&s);
    for (key, value) in [
        ("tracking", json!(50000)),
        ("tracking", json!(-1001)),
        ("kerning", json!(50000)),
        ("kern", json!(-1001)),
        ("leading", json!(9000)),
        ("leading_pt", json!(90000)),
        ("leading_pt", json!(0)),
        ("baselineShift", json!(1297)),
        ("baseline_shift_pt", json!(-9999)),
        ("verticalScale", json!(5000)),
        ("horizontalScale", json!(-1)),
        ("vertical_scale", json!(50)),
        ("horizontal_scale", json!(1e300)),
    ] {
        let attrs = json!({ key: value, "underline": true });
        for (cmd, params) in [
            ("type.characterStyle.set", json!({"id": c, "name": "Renamed", "attrs": attrs})),
            ("type.paragraphStyle.set", json!({"id": p, "name": "Renamed", "attrs": attrs})),
            ("type.characterStyle.new", json!({"attrs": attrs})),
            ("type.paragraphStyle.new", json!({"attrs": attrs})),
        ] {
            let err = s.execute(cmd, params).unwrap_err().to_string();
            assert!(err.contains(key), "{cmd} {key}: {err}");
            assert_eq!(stored(&s), before, "{cmd} {key} changed the document");
        }
    }
}

#[test]
fn a_refused_range_leaves_a_floating_selection_floating() {
    let mut s = session();
    let c = s.execute("type.characterStyle.new", json!({"name": "C"})).unwrap()["id"].clone();
    let p = s.execute("type.paragraphStyle.new", json!({"name": "P"})).unwrap()["id"].clone();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    let before = stored(&s);
    for (key, value) in [("tracking", json!(50000)), ("size_pt", json!(5000)), ("kerning", json!(50000)), ("baseline_shift_pt", json!(-9999))] {
        let attrs = json!({ key: value });
        for (cmd, params) in [
            ("type.characterStyle.set", json!({"id": c, "attrs": attrs})),
            ("type.paragraphStyle.set", json!({"id": p, "attrs": attrs})),
            ("type.characterStyle.new", json!({"attrs": attrs})),
            ("type.paragraphStyle.new", json!({"attrs": attrs})),
        ] {
            let err = s.execute(cmd, params).unwrap_err().to_string();
            assert!(err.contains(key), "{cmd} {key}: {err}");
            assert_eq!(stored(&s), before, "{cmd} {key} changed the document");
            assert!(s.active().unwrap().floating.is_some(), "{cmd} {key} dropped the floating selection");
        }
    }
}

/// The stored attribute `key` of the character style `id`, `None` when absent.
fn attr(s: &Session, id: &Value, key: &str) -> Option<Value> {
    let st = &s.active().unwrap().doc.text_styles;
    st.character.iter().find(|d| Some(u64::from(d.id)) == id.as_u64()).unwrap().attrs.get(key).cloned()
}

/// Equal, numbers up to the `f32` they are stored as.
fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-6,
        _ => a == b,
    }
}

#[test]
fn the_limits_and_zero_scales_are_stored() {
    let mut s = session();
    // Each row starts from a style that has a leading and a manual kerning, so a key that is
    // ignored or not cleared leaves those values and fails its row.
    for (attrs, expected) in [
        (
            json!({"tracking": -1000, "kerning": 10000, "leading": 0.01, "baselineShift": 1296, "verticalScale": 1000, "horizontalScale": 0}),
            vec![
                ("tracking", json!(-1000)),
                ("kerning", json!("Off")),
                ("kern", json!(10000)),
                ("leading_pt", json!(0.01)),
                ("baseline_shift_pt", json!(1296)),
                ("vertical_scale", json!(10)),
                ("horizontal_scale", json!(0)),
            ],
        ),
        (
            json!({"kern": -1000, "leading_pt": 5000, "baseline_shift_pt": -1296, "vertical_scale": 10, "horizontal_scale": 0}),
            vec![
                ("kern", json!(-1000)),
                ("leading_pt", json!(5000)),
                ("baseline_shift_pt", json!(-1296)),
                ("vertical_scale", json!(10)),
                ("horizontal_scale", json!(0)),
            ],
        ),
        (json!({"leading": "auto", "kerning": "optical"}), vec![("leading_pt", json!(null)), ("kerning", json!("Optical")), ("kern", json!(0))]),
        (json!({"leading_pt": null, "kerning": "off"}), vec![("leading_pt", json!(null)), ("kerning", json!("Off")), ("kern", json!(0))]),
        (json!({"kerning": "metrics"}), vec![("kerning", json!("Metrics")), ("kern", json!(0))]),
    ] {
        let c = s.execute("type.characterStyle.new", json!({"name": "C"})).unwrap()["id"].clone();
        s.execute("type.characterStyle.set", json!({"id": c, "attrs": {"leading_pt": 12, "kern": 5}})).unwrap();
        s.execute("type.characterStyle.set", json!({"id": c, "attrs": attrs})).unwrap();
        for (key, value) in expected {
            let got = attr(&s, &c, key).unwrap_or(Value::Null);
            assert!(same(&got, &value), "{attrs}: {key} is {got}, want {value}: {:?}", s.active().unwrap().doc.text_styles.character);
        }
    }
    let c = s.execute("type.characterStyle.new", json!({"name": "C"})).unwrap()["id"].clone();
    s.execute("type.characterStyle.set", json!({"id": c, "attrs": {"verticalScale": 50}})).unwrap();
    s.execute("type.characterStyle.set", json!({"id": c, "attrs": {"verticalScale": 0}})).unwrap();
    assert_eq!(attr(&s, &c, "vertical_scale").and_then(|v| v.as_f64()), Some(0.0));
}
