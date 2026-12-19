//! Type › Match Font… (#17510) through its command: the box searches the visible composite, a
//! chosen result gives the selected type layers its face as one "Set Character Style" state, a
//! pixel layer leaves the document alone, the rows read the font favourites, and bad params are
//! refused instead of panicking.

use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::Session;
use crate::type_match_font_cmds::{COMMAND, default_box};

const MONO: &str = "JetBrains Mono";

/// A 1000×500 white document with one line of `family` type inside the default box.
fn session_with(family: &str) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 500, "background": "white"})).unwrap();
    let id = s.execute("type.create", json!({"x": 200, "y": 280, "text": "Handgloves", "size": 72, "font": family, "color": "#000000"})).unwrap()["layer"]
        .as_u64()
        .map(LayerId)
        .unwrap();
    (s, id)
}

fn past(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn family_of(s: &Session, id: LayerId) -> String {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.char_runs()[0].style.font_family.clone(),
        _ => panic!("layer {} is not a type layer", id.0),
    }
}

fn results(reply: &Value) -> Vec<Value> {
    reply["results"].as_array().cloned().unwrap_or_default()
}

/// The first result row of `family`.
fn row_of(reply: &Value, family: &str) -> Value {
    results(reply).into_iter().find(|r| r["family"] == family).unwrap_or_else(|| panic!("no {family} row in {reply}"))
}

#[test]
fn the_default_box_ranks_the_face_of_the_text_inside_it_first() {
    let (mut s, _) = session_with(MONO);
    let before = past(&s);
    let reply = s.execute(COMMAND, json!({})).unwrap();
    let rows = results(&reply);
    assert!(!rows.is_empty() && rows.len() <= 10, "{reply}");
    assert_eq!(rows[0]["family"], MONO, "{reply}");
    assert_eq!(rows[0]["name"], format!("{} {}", rows[0]["family"].as_str().unwrap(), rows[0]["style"].as_str().unwrap()), "rows are named \"Family Style\"");
    assert_eq!(reply["found"], true);
    assert_eq!(past(&s), before, "a search adds no History state");
}

#[test]
fn a_box_without_text_finds_nothing() {
    let (mut s, id) = session_with(MONO);
    // Beside the text.
    let reply = s.execute(COMMAND, json!({"box": [0, 0, 150, 100]})).unwrap();
    assert_eq!(reply["found"], false, "{reply}");
    assert!(results(&reply).is_empty());
    // A hidden layer is not searched, as it is not on screen.
    s.execute("layer.setProps", json!({"layer": id.0, "visible": false})).unwrap();
    let reply = s.execute(COMMAND, json!({})).unwrap();
    assert_eq!(reply["found"], false, "the hidden type layer was read: {reply}");
}

#[test]
fn the_default_box_is_centred_at_80_by_75_percent() {
    // Measured on the reference application: 1000×500 → x 100–900, y ≈ 62–438; 400×300 → x ≈ 41–359, y ≈ 37–263.
    for (w, h, x0, x1, y0, y1) in [(1000, 500, 100.0, 900.0, 62.0, 438.0), (400, 300, 41.0, 359.0, 37.0, 263.0)] {
        let [x, y, bw, bh] = default_box(w, h);
        for (got, want) in [(x, x0), (x + bw, x1), (y, y0), (y + bh, y1)] {
            assert!((got - want).abs() <= 1.0, "{w}×{h}: {got} against the measured {want}");
        }
    }
}

#[test]
fn a_chosen_result_sets_every_selected_type_layer_in_one_character_style_state() {
    let (mut s, first) = session_with("Inter");
    let second =
        LayerId(s.execute("type.create", json!({"x": 40, "y": 450, "text": "Second", "size": 24, "font": "Inter"})).unwrap()["layer"].as_u64().unwrap());
    s.execute("layer.select", json!({"layers": [first.0, second.0]})).unwrap();
    let found = s.execute(COMMAND, json!({"box": [0, 0, 1000, 500]})).unwrap();
    let other = results(&found).into_iter().find(|r| r["family"] != "Inter").expect("a second family in the results");
    let before = past(&s);
    let reply = s.execute(COMMAND, json!({"font": other["name"]})).unwrap();
    let family = other["family"].as_str().unwrap();
    assert_eq!(reply["applied"]["family"], family, "{reply}");
    assert_eq!(reply["applied"]["style"], other["style"], "{reply}");
    assert_eq!(family_of(&s, first), family);
    assert_eq!(family_of(&s, second), family);
    assert_eq!(past(&s), before + 1, "one History state for both layers");
    assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("Set Character Style"));
}

#[test]
fn with_a_pixel_layer_active_the_document_is_left_alone() {
    let (mut s, id) = session_with(MONO);
    let row = row_of(&s.execute(COMMAND, json!({})).unwrap(), MONO);
    s.execute("layer.new.layer", json!({})).unwrap();
    let before = past(&s);
    let reply = s.execute(COMMAND, json!({"font": row["name"]})).unwrap();
    assert_eq!(reply["applied"]["family"], MONO, "the face is still reported for the Type tool's default: {reply}");
    assert_eq!(reply["layers"], json!([]));
    assert_eq!(past(&s), before, "no History state");
    assert_eq!(family_of(&s, id), MONO);
}

#[test]
fn rows_show_the_font_favourites() {
    let (mut s, _) = session_with(MONO);
    assert_eq!(row_of(&s.execute(COMMAND, json!({})).unwrap(), MONO)["favorite"], false);
    s.execute("type.font.favorite", json!({"family": MONO, "on": true})).unwrap();
    assert_eq!(row_of(&s.execute(COMMAND, json!({})).unwrap(), MONO)["favorite"], true);
}

#[test]
fn bad_params_are_refused() {
    let (mut s, _) = session_with(MONO);
    let before = past(&s);
    for p in [
        json!({"box": [0, 0, 10]}),
        json!({"box": [0, 0, 0, 10]}),
        json!({"box": [0, 0, -5, 10]}),
        json!({"box": ["a", 0, 10, 10]}),
        json!({"box": [1e300, 0, 10, 10]}),
        json!({"box": "all"}),
        json!({"script": "klingon"}),
        json!({"script": 3}),
        json!({"font": ""}),
        json!({"font": 7}),
        json!({"font": "No Such Font Regular"}),
        json!({"font": "Inter\u{0}Regular"}),
        json!([1, 2]),
    ] {
        assert!(s.execute(COMMAND, p.clone()).is_err(), "{p} was accepted");
    }
    assert_eq!(past(&s), before);
}

#[test]
fn the_command_needs_a_document() {
    let mut s = crate::session();
    assert!(!s.is_enabled(COMMAND));
    assert!(s.execute(COMMAND, json!({})).is_err());
}
