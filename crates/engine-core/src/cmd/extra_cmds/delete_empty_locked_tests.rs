//! #30018: File › Scripts › Delete All Empty Layers keeps what Lock All protects: the layer itself, a layer in a locked
//! group, and the groups around them. A partial lock protects nothing, and Layer › Delete › Hidden Layers is unchanged.

use photocraft_doc::{Layer, LayerId};
use serde_json::json;

use crate::Session;

const DELETE_EMPTY: &str = "file.scripts.deleteAllEmptyLayers";

/// A document whose Background is never empty, with one empty layer named "empty" above it.
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "empty"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    (s, id)
}

/// Puts the active layer into a new group, which becomes the active layer.
fn group(s: &mut Session) -> LayerId {
    s.execute("layer.groupLayers", json!({})).unwrap();
    s.active().unwrap().active_layer.unwrap()
}

fn lock(s: &mut Session, id: LayerId, lock: &str) {
    s.edit("lock", |doc, _| {
        assert!(doc.layer_mut(id).unwrap().locks.set(lock, true));
        Ok(())
    })
    .unwrap();
}

fn has(s: &Session, id: LayerId) -> bool {
    s.active().unwrap().doc.layer(id).is_some()
}

fn delete_empty(s: &mut Session) -> u64 {
    s.execute(DELETE_EMPTY, json!({})).unwrap()["deleted"].as_u64().unwrap()
}

#[test]
fn lock_all_keeps_an_empty_layer_and_the_groups_around_it() {
    let (mut s, empty) = session();
    lock(&mut s, empty, "all");
    assert_eq!(delete_empty(&mut s), 0);
    assert!(has(&s, empty), "on its own");

    let inner = group(&mut s);
    let outer = group(&mut s);
    assert_eq!(delete_empty(&mut s), 0);
    assert!([empty, inner, outer].iter().all(|id| has(&s, *id)), "in groups that hold nothing else");
}

#[test]
fn a_locked_group_keeps_the_empty_layers_in_it() {
    let (mut s, empty) = session();
    let inner = group(&mut s);
    let outer = group(&mut s);
    lock(&mut s, outer, "all");
    assert_eq!(delete_empty(&mut s), 0);
    assert!([empty, inner, outer].iter().all(|id| has(&s, *id)), "the lock comes from the group further up");
}

#[test]
fn a_locked_layer_does_not_protect_its_neighbours() {
    let (mut s, locked) = session();
    lock(&mut s, locked, "all");
    let kept = group(&mut s);
    s.execute("layer.new.layer", json!({})).unwrap();
    let neighbour = s.active().unwrap().active_layer.unwrap();
    s.edit("move into the group", |doc, _| {
        let at = doc.layers.iter().position(|l| l.id == neighbour);
        if let Some(at) = at {
            let l = doc.layers.remove(at);
            doc.layer_mut(kept).and_then(Layer::children_mut).unwrap().push(l);
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(delete_empty(&mut s), 1);
    assert!(has(&s, locked) && has(&s, kept) && !has(&s, neighbour));
}

#[test]
fn a_partial_lock_does_not_keep_an_empty_layer() {
    for partial in ["transparency", "pixels", "position", "artboard"] {
        let (mut s, empty) = session();
        lock(&mut s, empty, partial);
        assert_eq!(delete_empty(&mut s), 1, "{partial}");
        assert!(!has(&s, empty), "{partial}");
    }
}

#[test]
fn a_locked_group_without_layers_is_still_deleted() {
    let (mut s, empty) = session();
    let g = group(&mut s);
    s.edit("empty the group", |doc, _| {
        doc.layer_mut(g).and_then(Layer::children_mut).unwrap().clear();
        Ok(())
    })
    .unwrap();
    lock(&mut s, g, "all");
    assert_eq!(delete_empty(&mut s), 1);
    assert!(!has(&s, g) && !has(&s, empty));
}

#[test]
fn delete_hidden_layers_still_ignores_locks() {
    let (mut s, empty) = session();
    let g = group(&mut s);
    lock(&mut s, g, "all");
    lock(&mut s, empty, "all");
    s.edit("hide", |doc, _| {
        doc.layer_mut(empty).unwrap().visible = false;
        Ok(())
    })
    .unwrap();
    assert_eq!(s.execute("layer.delete.hiddenLayers", json!({})).unwrap()["deleted"], 1);
    assert!(has(&s, g) && !has(&s, empty));
}
