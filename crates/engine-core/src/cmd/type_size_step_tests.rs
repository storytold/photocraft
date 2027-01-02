//! #17901: ⇧⌘> / ⇧⌘< change the type size by 1 pt, 5 pt with ⌥, as the reference application
//! measures. A 1 pt step stops at 1 and 1296 pt; a 5 pt step that would pass them is ignored.
//! An explicit `by` and a size already below 1 pt keep the 0.1 pt floor.

use serde_json::{Value, json};

use crate::Session;
use photocraft_doc::LayerContent;

/// One point type layer of `size` pt, and its id. One narrow letter: at 1296 pt every letter costs a large raster.
fn layer(size: f64) -> (Session, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 200})).unwrap();
    let id = s.execute("type.create", json!({"x": 10, "y": 100, "text": "I", "size": size})).unwrap()["layer"].as_u64().unwrap();
    (s, id)
}

fn size(s: &Session, id: u64) -> f32 {
    match &s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        LayerContent::Text(t) => t.char_runs()[0].style.size_pt,
        other => panic!("{}", other.kind_name()),
    }
}

/// The size after pressing `key` `times` times from `from` pt.
fn pressed(from: f64, key: &str, times: usize, p: Value) -> f32 {
    let (mut s, id) = layer(from);
    for _ in 0..times {
        s.execute(key, p.clone()).unwrap_or_else(|e| panic!("{key}: {e}"));
    }
    size(&s, id)
}

#[test]
fn the_keys_step_one_point_and_five_with_alt() {
    assert_eq!(pressed(48.0, "type.increaseSize", 1, json!({})), 49.0);
    assert_eq!(pressed(48.0, "type.increaseSize", 3, json!({})), 51.0);
    assert_eq!(pressed(48.0, "type.decreaseSize", 1, json!({})), 47.0);
    assert_eq!(pressed(48.0, "type.increaseSizeMore", 1, json!({})), 53.0);
    assert_eq!(pressed(48.0, "type.decreaseSizeMore", 1, json!({})), 43.0);
    assert_eq!(pressed(48.5, "type.increaseSize", 1, json!({})), 49.5, "the fraction is kept");
}

#[test]
fn a_one_point_step_stops_at_the_limits() {
    assert_eq!(pressed(1295.0, "type.increaseSize", 2, json!({})), 1296.0);
    assert_eq!(pressed(2.0, "type.decreaseSize", 2, json!({})), 1.0);
}

#[test]
fn a_five_point_step_past_the_limits_is_ignored() {
    assert_eq!(pressed(1294.0, "type.increaseSizeMore", 1, json!({})), 1294.0);
    assert_eq!(pressed(4.0, "type.decreaseSizeMore", 1, json!({})), 4.0);
    assert_eq!(pressed(6.0, "type.decreaseSizeMore", 1, json!({})), 1.0, "landing on the limit is allowed");
}

/// A shown size the fields take, on a layer scaled up, converts below the smallest size: the layer keeps the smallest
/// one (#34701). A shown size the fields don't take is still refused.
#[test]
fn a_shown_size_that_converts_below_the_smallest_keeps_the_smallest() {
    let floor = crate::type_cmds::TYPE_SIZE_MIN_PT;
    let (mut s, id) = layer(30.0);
    s.execute("type.edit", json!({"layer": id, "transform": [2, 0, 0, 2, 10, 100]})).unwrap();
    for refused in [0.0, -5.0, floor / 2.0] {
        assert!(s.execute("type.setStyle", json!({"layer": id, "size": refused, "metricsAsShown": true})).is_err(), "{refused}");
        assert_eq!(size(&s, id), 30.0, "{refused}: nothing changed");
    }
    s.execute("type.setStyle", json!({"layer": id, "size": floor, "metricsAsShown": true})).unwrap();
    assert_eq!(size(&s, id), floor as f32);
}

#[test]
fn an_explicit_step_and_sizes_below_one_point_keep_the_smallest_size() {
    let floor = crate::type_cmds::TYPE_SIZE_MIN_PT as f32;
    assert_eq!(pressed(4.0, "type.decreaseSize", 1, json!({"by": 10})), floor);
    assert_eq!(pressed(0.5, "type.decreaseSize", 1, json!({})), floor);
    assert_eq!(pressed(0.5, "type.increaseSize", 1, json!({})), 1.5);
}

/// The size after pressing `key` `times` times on a 200 % layer whose stored size is `from` pt.
fn pressed_at_200(from: f64, key: &str, times: usize) -> f32 {
    let (mut s, id) = layer(from);
    s.execute("type.edit", json!({"layer": id, "transform": [2.0, 0.0, 0.0, 2.0, 0.0, 100.0]})).unwrap();
    for _ in 0..times {
        s.execute(key, json!({})).unwrap_or_else(|e| panic!("{key}: {e}"));
    }
    size(&s, id)
}

#[test]
fn the_key_limits_apply_to_the_shown_size_of_a_scaled_layer() {
    // Stored 1 pt shows 2 pt: one more step down reaches the shown 1 pt floor (stored 0.5).
    assert_eq!(pressed_at_200(1.0, "type.decreaseSize", 3), 0.5);
    // Stored 3 pt shows 6 pt: a 5 pt step lands exactly on the shown 1 pt floor.
    assert_eq!(pressed_at_200(3.0, "type.decreaseSizeMore", 1), 0.5);
    // Stored 647 pt shows 1294 pt: a 5 pt step would pass the shown 1296 pt and is ignored.
    assert_eq!(pressed_at_200(647.0, "type.increaseSizeMore", 1), 647.0);
    assert_eq!(pressed_at_200(647.0, "type.increaseSize", 3), 648.0);
}

#[test]
fn decreasing_a_tiny_size_never_increases_it() {
    let (mut s, id) = layer(10.0);
    s.execute("type.setStyle", json!({"layer": id, "size": 0.05})).unwrap();
    assert_eq!(size(&s, id), 0.05);
    for (command, params) in
        [("type.decreaseSize", json!({"layer": id})), ("type.decreaseSizeMore", json!({"layer": id})), ("type.decreaseSize", json!({"layer": id, "by": 0.02}))]
    {
        s.execute(command, params).unwrap();
        // The field's floor is 0.01 pt (#16179): a decrease stops there and never enlarges the text.
        assert!((0.01..=0.05).contains(&size(&s, id)), "{command}: {}", size(&s, id));
    }
}
