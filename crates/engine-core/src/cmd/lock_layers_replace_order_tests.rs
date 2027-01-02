//! #30766: the locks `layer.lockLayers` sets don't depend on the ones the layers had before. An Image lock that the same
//! call takes off no longer refuses the Transparency lock.

use photocraft_doc::{LayerId, Locks};
use serde_json::{Value, json};

use crate::Session;

const LOCK: &str = "layer.lockLayers";

fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    (s, id)
}

/// The locks after `ticked`, given as the Lock Layers dialog gives them, on a layer that has `before`.
fn locked(before: &Value, ticked: &Value) -> Locks {
    let (mut s, id) = session();
    s.execute(LOCK, before.clone()).unwrap();
    s.execute(LOCK, ticked.clone()).unwrap();
    s.active().unwrap().doc.layer(id).unwrap().locks
}

fn ticks(transparency: bool, pixels: bool, position: bool, all: bool) -> Value {
    json!({"transparency": transparency, "pixels": pixels, "position": position, "all": all})
}

#[test]
fn transparency_replaces_an_image_lock() {
    let image = json!({"pixels": true});
    let only = locked(&image, &json!({"transparency": true, "pixels": false}));
    assert_eq!(only, Locks { transparency: true, ..Locks::default() });
    let with_position = locked(&image, &json!({"transparency": true, "pixels": false, "position": true}));
    assert_eq!(with_position, Locks { transparency: true, position: true, ..Locks::default() });
}

#[test]
fn the_locks_before_make_no_difference() {
    let sets: Vec<Value> = (0..16).map(|n| ticks(n & 1 != 0, n & 2 != 0, n & 4 != 0, n & 8 != 0)).collect();
    let unlocked = ticks(false, false, false, false);
    for ticked in &sets {
        let expected = locked(&unlocked, ticked);
        for before in &sets {
            assert_eq!(locked(before, ticked), expected, "{ticked} after {before}");
        }
    }
}

#[test]
fn an_image_lock_that_stays_still_holds_transparency_off() {
    let image = Locks { pixels: true, ..Locks::default() };
    assert_eq!(locked(&json!({"pixels": true}), &json!({"transparency": true})), image);
    assert_eq!(locked(&json!({"transparency": true}), &json!({"transparency": true, "pixels": true})), image);
}
