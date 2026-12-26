//! #29182: the style commands refuse out-of-range indents, spacing and auto leading and unknown caps and
//! kerning words.

use super::*;

const COMMANDS: [&str; 4] = ["type.paragraphStyle.set", "type.paragraphStyle.new", "type.characterStyle.set", "type.characterStyle.new"];

/// A document with one style of each kind, and their ids.
fn session() -> (Session, u64, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    let p = s.execute("type.paragraphStyle.new", json!({"fromSelection": false})).unwrap()["id"].as_u64().unwrap();
    let c = s.execute("type.characterStyle.new", json!({"fromSelection": false})).unwrap()["id"].as_u64().unwrap();
    (s, p, c)
}

#[test]
fn bad_values_are_refused_and_change_nothing() {
    let (mut s, p, c) = session();
    let before = (s.active().unwrap().doc.text_styles.clone(), s.active().unwrap().history.entries().len());
    let spacing = [
        "startIndent",
        "endIndent",
        "firstLineIndent",
        "spaceBefore",
        "spaceAfter",
        "start_indent_pt",
        "end_indent_pt",
        "first_line_indent_pt",
        "space_before_pt",
        "space_after_pt",
    ];
    let range = "must be between -1296 and 1296 pt";
    let mut bad_values: Vec<(&str, Value, &str)> = spacing.iter().flat_map(|&k| [(k, json!(1297), range), (k, json!(-1297), range)]).collect();
    bad_values.extend([("caps", json!("nonsense"), "smallCaps"), ("kerning", json!("nonsense"), "optical")]);
    // Auto leading (#29173).
    bad_values.extend([-1.0, 501.0].map(|v| ("autoLeading", json!(v), "between 0 and 500 %")));
    bad_values.extend([-0.1, 5.1].map(|v| ("auto_leading", json!(v), "between 0 and 5")));
    // Spacing out of its range, and out of order.
    let row = |minimum: f64, desired: f64, maximum: f64| json!({"minimum": minimum, "desired": desired, "maximum": maximum});
    bad_values.extend([
        ("wordSpacing", row(80.0, 100.0, 1001.0), "between 0 and 1000 %"),
        ("letterSpacing", row(-101.0, 0.0, 0.0), "between -100 and 500 %"),
        ("glyphScaling", row(100.0, 90.0, 100.0), "minimum <= desired <= maximum"),
        ("word_spacing", row(0.8, 1.0, 10.1), "between 0 and 10"),
    ]);
    for cmd in COMMANDS {
        let id = if cmd.starts_with("type.paragraphStyle") { p } else { c };
        for (key, value, hint) in &bad_values {
            let mut attrs = Map::new();
            attrs.insert("size".into(), json!(20));
            attrs.insert((*key).into(), value.clone());
            // Each command takes only its own parameters.
            let params = if cmd.ends_with(".set") {
                json!({"id": id, "name": "Other", "attrs": attrs})
            } else {
                json!({"name": "Other", "attrs": attrs, "fromSelection": false})
            };
            let r = s.execute(cmd, params);
            assert!(matches!(r, Err(EngineError::BadParams { ref msg, .. }) if msg.contains(key) && msg.contains(hint)), "{cmd} {key} {value}: {r:?}");
        }
    }
    let after = (s.active().unwrap().doc.text_styles.clone(), s.active().unwrap().history.entries().len());
    assert_eq!(after, before);
}

#[test]
fn limits_and_known_words_are_stored() {
    let (mut s, p, _) = session();
    s.execute("type.paragraphStyle.set", json!({"id": p, "attrs": {"startIndent": -1296, "space_after_pt": 1296}})).unwrap();
    let words = [
        ("caps", json!("normal"), "Normal"),
        ("caps", json!("small"), "SmallCaps"),
        ("caps", json!("all"), "AllCaps"),
        ("caps", json!("smallCaps"), "SmallCaps"),
        ("caps", json!("allCaps"), "AllCaps"),
        ("caps", json!("Normal"), "Normal"),
        ("caps", json!("SmallCaps"), "SmallCaps"),
        ("caps", json!("AllCaps"), "AllCaps"),
        ("kerning", json!("OFF"), "Off"),
        ("kerning", json!("metrics"), "Metrics"),
        ("kerning", json!("none"), "Off"),
        ("kerning", json!("Optical"), "Optical"),
        ("kerning", json!("0"), "Off"),
        ("kerning", json!("optical"), "Optical"),
        ("kerning", json!(50), "Off"),
    ];
    for (key, value, stored) in words {
        s.execute("type.paragraphStyle.set", json!({"id": p, "attrs": {key: value}})).unwrap();
        let st = &s.active().unwrap().doc.text_styles;
        assert_eq!(st.para_style(p as u32).unwrap().char_attrs.get(key).and_then(Value::as_str), Some(stored), "{key} {value}");
    }
    let st = &s.active().unwrap().doc.text_styles;
    let attrs = &st.para_style(p as u32).unwrap().para_attrs;
    assert_eq!(attrs.get("start_indent_pt").and_then(Value::as_f64), Some(-1296.0));
    assert_eq!(attrs.get("space_after_pt").and_then(Value::as_f64), Some(1296.0));
}

#[test]
fn a_stored_larger_value_does_not_block_other_changes() {
    let (mut s, p, _) = session();
    s.edit("Load", |doc, _| {
        if let Some(d) = doc.text_styles.para_style_mut(p as u32) {
            d.para_attrs.insert("start_indent_pt".into(), json!(5000.0));
        }
        Ok(())
    })
    .unwrap();
    s.execute("type.paragraphStyle.set", json!({"id": p, "attrs": {"end_indent_pt": 10}})).unwrap();
    let st = &s.active().unwrap().doc.text_styles;
    let attrs = &st.para_style(p as u32).unwrap().para_attrs;
    assert_eq!(attrs.get("start_indent_pt").and_then(Value::as_f64), Some(5000.0));
    assert_eq!(attrs.get("end_indent_pt").and_then(Value::as_f64), Some(10.0));
}
