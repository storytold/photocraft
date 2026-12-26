//! #29151: `type.setStyle` stores a paragraph's hyphenation limits, and refuses one outside its range.

use serde_json::{Value, json};

use crate::Session;

fn state(s: &mut Session, ids: &[u64]) -> (usize, Vec<Value>) {
    let paragraphs = ids.iter().map(|id| s.execute("type.info", json!({"layer": id})).unwrap()["paragraphs"].clone()).collect();
    (s.active().unwrap().history.entries().len(), paragraphs)
}

#[test]
fn hyphenation_limits_are_stored_in_range_and_refused_outside_it() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
    let ids: Vec<u64> = ["One\nTwo", "Three"]
        .iter()
        .map(|t| s.execute("type.create", json!({"text": t, "size": 18, "x": 20, "y": 60})).unwrap()["layer"].as_u64().unwrap())
        .collect();
    let before = state(&mut s, &ids);
    let refused = [
        ("hyphenateWordSize", json!([2, 27, 6.5, "6"])),
        ("hyphenateAfterFirst", json!([0, 16])),
        ("hyphenateBeforeLast", json!([0, 16])),
        ("hyphenateLimit", json!([-1, 26])),
        ("hyphenationZone", json!([-0.1, 8640.5])),
        ("hyphenateCapitalized", json!([1])),
    ];
    for (key, values) in refused {
        for value in values.as_array().unwrap() {
            let error = s.execute("type.setStyle", json!({"layers": ids, "hyphenate": true, key: value})).unwrap_err().to_string();
            assert!(error.contains(key), "{key} {value}: {error}");
        }
    }
    assert_eq!(state(&mut s, &ids), before, "a refused call changes nothing");

    let limits = json!({"hyphenateWordSize": 26, "hyphenateAfterFirst": 1, "hyphenateBeforeLast": 15, "hyphenateLimit": 25,
        "hyphenationZone": 8640, "hyphenateCapitalized": false});
    let mut params = limits.clone();
    params["layers"] = json!(ids);
    params["hyphenate"] = json!(true);
    s.execute("type.setStyle", params).unwrap();
    // Switching hyphenation off keeps its limits.
    s.execute("type.setStyle", json!({"layers": ids, "hyphenate": false})).unwrap();
    let after = state(&mut s, &ids);
    assert_eq!(after.0, before.0 + 2, "one history state per call, however many layers and paragraphs");
    for style in after.1.iter().flat_map(|p| p.as_array().unwrap()).map(|p| &p["style"]) {
        let stored = json!({"hyphenateWordSize": style["hyphenate_word_size"], "hyphenateAfterFirst": style["hyphenate_after_first"],
            "hyphenateBeforeLast": style["hyphenate_before_last"], "hyphenateLimit": style["hyphenate_limit"],
            "hyphenationZone": style["hyphenation_zone"].as_f64().map(|z| z as u64), "hyphenateCapitalized": style["hyphenate_capitalized"]});
        assert_eq!(stored, limits);
        assert_eq!(style["hyphenate"], json!(false));
    }
}
