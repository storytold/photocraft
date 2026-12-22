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
fn the_limits_and_zero_scales_are_stored() {
    let mut s = session();
    let c = s.execute("type.characterStyle.new", json!({"name": "C"})).unwrap()["id"].clone();
    for attrs in [
        json!({"tracking": -1000, "kerning": 10000, "leading": 0.01, "baselineShift": 1296, "verticalScale": 1000, "horizontalScale": 0}),
        json!({"kern": -1000, "leading_pt": 5000, "baseline_shift_pt": -1296, "vertical_scale": 10, "horizontal_scale": 0}),
        json!({"leading": "auto", "kerning": "optical"}),
        json!({"leading_pt": null, "kerning": "off"}),
    ] {
        s.execute("type.characterStyle.set", json!({"id": c, "attrs": attrs})).unwrap();
    }
    s.execute("type.characterStyle.set", json!({"id": c, "attrs": {"verticalScale": 0}})).unwrap();
    let st = &s.active().unwrap().doc.text_styles;
    let def = st.character.iter().find(|d| Some(u64::from(d.id)) == c.as_u64()).unwrap();
    assert_eq!(def.attrs.get("vertical_scale").and_then(Value::as_f64), Some(0.0), "{:?}", def.attrs);
}
