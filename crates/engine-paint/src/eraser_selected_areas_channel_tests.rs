//! #19315: real `paint.stroke` runs on a Selected Areas alpha channel, so the rule in
//! `stroke_target` that picks the Eraser (`erase` on, outside Clear mode) is covered end to end.
//! The Eraser's background colour is reversed before it lands as selection strength (#19165);
//! a Clear-mode Brush stroke, which also sends `erase`, and the Eraser on a Masked Areas channel
//! keep the colour as it is.

use crate::Session;
use serde_json::{Value, json};

/// Dabs the background colour black at (20, 20) and white at (40, 20) on alpha channel 0 with
/// `extra` params, then returns the strength Load Selection reads at those points and at the
/// untouched (60, 20).
fn stroke_and_load(indicates: &str, extra: &Value) -> [f32; 3] {
    let mut s: Session = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60, "depth": 8})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": indicates})).unwrap();
    for (gray, x) in [(0.0, 20.5), (1.0, 40.5)] {
        s.tools.background = [gray, gray, gray, 1.0];
        let mut p = json!({"points": [[x, 20.5]], "size": 13, "hardness": 1.0, "opacity": 1.0, "target": {"channel": 0}});
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        s.execute("paint.stroke", p).unwrap();
    }
    s.execute("select.loadSelection", json!({"channel": "Alpha 1"})).unwrap();
    let selection = s.active().unwrap().doc.selection.as_ref().expect("the painted alpha loads");
    [selection.sample_channel(20, 20, 0), selection.sample_channel(40, 20, 0), selection.sample_channel(60, 20, 0)]
}

#[test]
fn the_eraser_on_a_selected_areas_channel_paints_the_inverse_strength() {
    assert_eq!(stroke_and_load("selected", &json!({"erase": true})), [1.0, 0.0, 0.0]);
}

#[test]
fn a_clear_mode_stroke_on_a_selected_areas_channel_keeps_the_background_colour() {
    assert_eq!(stroke_and_load("selected", &json!({"erase": true, "mode": "clear"})), [0.0, 1.0, 0.0]);
    assert_eq!(stroke_and_load("selected", &json!({"mode": "clear"})), [0.0, 1.0, 0.0], "Clear without the erase flag");
}

#[test]
fn the_eraser_and_clear_on_a_masked_areas_channel_keep_the_background_colour() {
    assert_eq!(stroke_and_load("masked", &json!({"erase": true})), [0.0, 1.0, 0.0], "Eraser");
    assert_eq!(stroke_and_load("masked", &json!({"erase": true, "mode": "clear"})), [0.0, 1.0, 0.0], "Clear");
}
