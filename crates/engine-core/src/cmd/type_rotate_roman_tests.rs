//! #16375: the `rotateRoman` character key of `type.create` and `type.setStyle` turns vertical type's roman text
//! along the column (PSD `BaselineDirection` 2), as text imported from such a PSD already is; `false` sets it upright
//! again, one character per em.

use serde_json::{Value, json};

use crate::Session;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 400})).unwrap();
    s
}

/// Narrow roman letters: upright they take an em each, turned along the column only their advance widths.
const NARROW: &str = "illi";

fn create(s: &mut Session, extra: Value) -> u64 {
    let mut p = json!({"text": NARROW, "x": 200, "y": 40, "size": 40, "orientation": "vertical"});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(extra.clone());
    }
    s.execute("type.create", p).unwrap()["layer"].as_u64().unwrap()
}

fn info(s: &mut Session, layer: u64) -> Value {
    s.execute("type.info", json!({"layer": layer})).unwrap()
}

/// Whether every run of the layer turns its roman text.
fn rotated(s: &mut Session, layer: u64) -> bool {
    let i = info(s, layer);
    let runs = i["runs"].as_array().unwrap().clone();
    assert!(!runs.is_empty(), "{i}");
    runs.iter().all(|r| r["style"]["rotate_roman"] == json!(true))
}

/// The length of the layer's first column, along the column.
fn column_length(s: &mut Session, layer: u64) -> f64 {
    let i = info(s, layer);
    let line = &i["lines"][0];
    line["x1"].as_f64().unwrap() - line["x0"].as_f64().unwrap()
}

#[test]
fn create_turns_roman_text_along_the_column() {
    let mut s = session();
    let upright = create(&mut s, json!({}));
    let turned = create(&mut s, json!({"rotateRoman": true}));
    assert!(!rotated(&mut s, upright), "new vertical text stands upright by default");
    assert!(rotated(&mut s, turned), "rotateRoman: true turns it");
    let (up, along) = (column_length(&mut s, upright), column_length(&mut s, turned));
    assert!(along > 0.0, "the turned column has a length: {along}");
    assert!(along < up, "narrow letters turned along the column take less of it than one em each upright: {along} vs {up}");
}

#[test]
fn set_style_turns_a_layer_and_sets_it_upright_again() {
    let mut s = session();
    let layer = create(&mut s, json!({}));
    let upright = column_length(&mut s, layer);
    let steps = s.active().unwrap().history.past_len();
    s.execute("type.setStyle", json!({"layer": layer, "rotateRoman": true})).unwrap();
    assert!(rotated(&mut s, layer));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "one history state");
    assert!(column_length(&mut s, layer) < upright, "the column got shorter");
    s.execute("type.setStyle", json!({"layer": layer, "rotateRoman": false})).unwrap();
    assert!(!rotated(&mut s, layer));
    assert!((column_length(&mut s, layer) - upright).abs() < 0.5, "upright again, as long as before");
}

/// #32333: a PSD holds one of the two settings, so `tateChuYoko` ends `rotateRoman` and the other way round. Off by
/// default; on, the characters share one cell of the column.
#[test]
fn tate_chu_yoko_and_rotate_roman_end_each_other() {
    let mut s = session();
    let layer = create(&mut s, json!({}));
    let mut set = |props: Value| {
        let mut p = json!({"layer": layer});
        p.as_object_mut().unwrap().extend(props.as_object().unwrap().clone());
        s.execute("type.setStyle", p).unwrap();
        let style = info(&mut s, layer)["runs"][0]["style"].clone();
        (style["rotate_roman"] == json!(true), style["tate_chu_yoko"] == json!(true), column_length(&mut s, layer))
    };
    let (_, on, upright) = set(json!({"size": 40}));
    assert!(!on, "off by default");
    set(json!({"rotateRoman": true}));
    let (turned, on, cell) = set(json!({"tateChuYoko": true}));
    assert!(on && !turned);
    assert!((cell * NARROW.len() as f64 - upright).abs() < 1.0, "all in the room of one: {cell} vs {upright}");
    let (turned, on, _) = set(json!({"rotateRoman": true}));
    assert!(turned && !on);
}

#[test]
fn set_style_turns_only_the_selected_characters() {
    let mut s = session();
    let layer = create(&mut s, json!({}));
    s.execute("type.setStyle", json!({"layer": layer, "range": [1, 3], "rotateRoman": true})).unwrap();
    let i = info(&mut s, layer);
    let runs: Vec<(u64, u64, bool)> = i["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["start"].as_u64().unwrap(), r["end"].as_u64().unwrap(), r["style"]["rotate_roman"] == json!(true)))
        .collect();
    let turned_at = |c: u64| runs.iter().any(|&(a, b, on)| on && a <= c && c < b);
    assert!(!turned_at(0) && turned_at(1) && turned_at(2) && !turned_at(3), "only characters 1 and 2 turn: {runs:?}");
}
