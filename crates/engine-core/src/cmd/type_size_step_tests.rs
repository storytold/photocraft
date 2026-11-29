//! #17901: ⇧⌘> / ⇧⌘< change the type size by 1 pt, 5 pt with ⌥, as the reference application
//! measures. A 1 pt step stops at 1 and 1296 pt; a 5 pt step that would pass them is ignored.
//! An explicit `by` and a size already below 1 pt keep the 0.1 pt floor.

use serde_json::{Value, json};

use crate::Session;
use photocraft_doc::LayerContent;

/// One point type layer of `size` pt, and its id.
fn layer(size: f64) -> (Session, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 200})).unwrap();
    let id = s.execute("type.create", json!({"x": 10, "y": 100, "text": "ABCDEFGH", "size": size})).unwrap()["layer"].as_u64().unwrap();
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
    assert_eq!(pressed(1293.0, "type.increaseSize", 4, json!({})), 1296.0);
    assert_eq!(pressed(4.0, "type.decreaseSize", 5, json!({})), 1.0);
}

#[test]
fn a_five_point_step_past_the_limits_is_ignored() {
    assert_eq!(pressed(1294.0, "type.increaseSizeMore", 1, json!({})), 1294.0);
    assert_eq!(pressed(4.0, "type.decreaseSizeMore", 1, json!({})), 4.0);
    assert_eq!(pressed(6.0, "type.decreaseSizeMore", 1, json!({})), 1.0, "landing on the limit is allowed");
}

#[test]
fn an_explicit_step_and_sizes_below_one_point_keep_the_smallest_size() {
    let floor = crate::type_cmds::TYPE_SIZE_MIN_PT as f32;
    assert_eq!(pressed(4.0, "type.decreaseSize", 1, json!({"by": 10})), floor);
    assert_eq!(pressed(0.5, "type.decreaseSize", 1, json!({})), floor);
    assert_eq!(pressed(0.5, "type.increaseSize", 1, json!({})), 1.5);
}
