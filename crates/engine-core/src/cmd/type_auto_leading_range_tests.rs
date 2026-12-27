//! #29165: `autoLeading` takes 0 % to 500 %; a value outside is refused and changes nothing.

use serde_json::{Value, json};

use crate::Session;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
    s
}

/// #31473: the choice of what leading is measured between is set and reported, and a typo is refused.
#[test]
fn the_leading_reference_is_set_and_a_typo_refused() {
    let mut s = session();
    let id = s.execute("type.create", json!({"text": "AB", "x": 20, "y": 60})).unwrap()["layer"].as_u64().unwrap();
    let stored = |s: &mut Session| s.execute("type.info", json!({"layer": id})).unwrap()["paragraphs"][0]["style"]["leading_reference"].clone();
    assert_eq!(stored(&mut s), "BottomToBottom");
    s.execute("type.setStyle", json!({"layer": id, "leadingReference": "topToTop"})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Set Paragraph Style"));
    assert!(s.execute("type.setStyle", json!({"layer": id, "leadingReference": "top"})).is_err());
    assert_eq!(stored(&mut s), "TopToTop");
}

/// The first paragraph's auto leading as stored: a fraction of 100 %.
fn auto_leading(s: &mut Session, id: u64) -> f64 {
    s.execute("type.info", json!({"layer": id})).unwrap()["paragraphs"][0]["style"]["auto_leading"].as_f64().unwrap()
}

fn states(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

#[test]
fn auto_leading_outside_0_to_500_percent_is_refused() {
    let mut s = session();
    let id = s.execute("type.create", json!({"text": "AB", "size": 18, "x": 20, "y": 60})).unwrap()["layer"].as_u64().unwrap();
    let before = states(&s);

    for value in [json!(-50), json!(501), json!(1e12)] {
        let calls: [(&str, Value); 3] = [
            ("type.create", json!({"text": "CD", "x": 20, "y": 60, "autoLeading": value})),
            ("type.setStyle", json!({"layer": id, "autoLeading": value})),
            ("type.edit", json!({"layer": id, "replace": {"start": 0, "end": 1, "text": "Z"}, "paragraph": {"autoLeading": value}})),
        ];
        for (command, params) in calls {
            let error = s.execute(command, params).unwrap_err().to_string();
            assert!(error.contains("autoLeading must be between 0 and 500 %"), "{command} {value}: {error}");
        }
    }
    assert_eq!(states(&s), before, "a refused call adds no history state");
    assert!((auto_leading(&mut s, id) - 1.2).abs() < 1e-6, "a refused call changes nothing");

    for percent in [0, 120, 200, 500] {
        s.execute("type.setStyle", json!({"layer": id, "autoLeading": percent})).unwrap();
        assert!((auto_leading(&mut s, id) - f64::from(percent) / 100.0).abs() < 1e-6, "{percent} % is kept");
    }
}

#[test]
fn a_refused_auto_leading_leaves_a_floating_selection_floating() {
    let mut s = session();
    let id = s.execute("type.create", json!({"text": "AB", "size": 18, "x": 20, "y": 60})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    let before = states(&s);

    let calls: [(&str, Value); 3] = [
        ("type.create", json!({"text": "CD", "x": 20, "y": 60, "autoLeading": 501})),
        ("type.setStyle", json!({"layer": id, "autoLeading": 501})),
        ("type.edit", json!({"layer": id, "replace": {"start": 0, "end": 1, "text": "Z"}, "paragraph": {"autoLeading": -50}})),
    ];
    for (command, params) in calls {
        let error = s.execute(command, params).unwrap_err().to_string();
        assert!(error.contains("autoLeading must be between 0 and 500 %"), "{command}: {error}");
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "{command}: the piece still floats");
        assert_eq!(states(&s), before, "{command}: no History step");
    }
}

#[test]
fn auto_leading_in_character_only_places_is_not_read_and_not_refused() {
    let mut s = session();
    let id = s.execute("type.create", json!({"text": "AB", "size": 18, "x": 20, "y": 60})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 0, "end": 1, "text": "Z"}, "autoLeading": 501})).unwrap();
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 0, "end": 1, "text": "Y"}, "runs": [{"start": 0, "end": 1, "autoLeading": -5}]})).unwrap();
    assert!((auto_leading(&mut s, id) - 1.2).abs() < 1e-6, "the paragraph-only field in a character place changes nothing");
}
