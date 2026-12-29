//! #29156: `type.setStyle` stores a paragraph's word spacing, letter spacing and glyph scaling, and refuses values out
//! of order or outside their limits.

use serde_json::{Value, json};

use crate::Session;

fn styles(s: &mut Session, id: u64) -> Vec<Value> {
    let info = s.execute("type.info", json!({ "layer": id })).unwrap();
    info["paragraphs"].as_array().unwrap().iter().map(|p| p["style"].clone()).collect()
}

fn percent(style: &Value, key: &str) -> [i64; 3] {
    ["minimum", "desired", "maximum"].map(|v| (style[key][v].as_f64().unwrap() * 100.0).round() as i64)
}

fn range([minimum, desired, maximum]: [i64; 3]) -> Value {
    json!({"minimum": minimum, "desired": desired, "maximum": maximum})
}

#[test]
fn spacing_is_stored_per_paragraph_in_one_state_and_refused_outside_its_limits() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
    let ids: Vec<u64> = ["One\nTwo", "Three"]
        .iter()
        .map(|t| s.execute("type.create", json!({"text": t, "size": 18, "x": 20, "y": 60})).unwrap()["layer"].as_u64().unwrap())
        .collect();
    let states = |s: &Session| s.active().unwrap().history.entries().len();
    let before = states(&s);
    for id in &ids {
        for style in styles(&mut s, *id) {
            assert_eq!(["word_spacing", "letter_spacing", "glyph_scaling"].map(|k| percent(&style, k)), [[80, 100, 133], [0, 0, 0], [100, 100, 100]]);
        }
    }
    let refused = [
        ("wordSpacing", range([-1, 100, 133])),
        ("wordSpacing", range([80, 100, 1001])),
        ("wordSpacing", range([101, 100, 133])),
        ("wordSpacing", json!(100)),
        ("wordSpacing", json!({"desired": 100})),
        ("letterSpacing", range([-101, 0, 0])),
        ("letterSpacing", range([0, 1, 0])),
        ("glyphScaling", range([49, 100, 100])),
        ("glyphScaling", range([100, 100, 201])),
    ];
    for (key, value) in refused {
        let error = s.execute("type.setStyle", json!({"layers": ids, key: value})).unwrap_err().to_string();
        assert!(error.contains(key), "{key} {value}: {error}");
    }
    assert_eq!(states(&s), before, "a refused call adds no history state");

    let (word, letter, glyph) = ([0, 200, 1000], [-100, 20, 500], [50, 150, 200]);
    s.execute("type.setStyle", json!({"layers": ids, "wordSpacing": range(word), "letterSpacing": range(letter), "glyphScaling": range(glyph)})).unwrap();
    assert_eq!(states(&s), before + 1, "one history state for every layer and paragraph");
    assert_eq!(s.active().unwrap().history.entries().last().map(|n| n.to_string()).as_deref(), Some("Set Paragraph Style"));
    for id in &ids {
        for style in styles(&mut s, *id) {
            assert_eq!(["word_spacing", "letter_spacing", "glyph_scaling"].map(|k| percent(&style, k)), [word, letter, glyph]);
        }
    }
}
