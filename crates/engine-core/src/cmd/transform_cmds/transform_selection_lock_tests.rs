//! #28136: with a selection on a pixel layer, Lock image pixels refuses Warp, Free Transform and the flips, and
//! Lock position lets them run; without one it is the reverse. Lock all refuses both. A layer with a linked vector
//! mask is refused by Lock position too, since the path moves whole.

use super::*;

/// A document with a selected 20 x 20 red block on layer "A" (selected part: its left half), `locks` set on it.
fn session(selection: bool, locks: Value) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(30, 30, 50, 50), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    if selection {
        s.execute("select.rect", json!({"x": 30, "y": 30, "width": 10, "height": 20})).unwrap();
    }
    s.execute("layer.setProps", json!({ "locks": locks })).unwrap();
    s
}

fn commands() -> [(&'static str, Value); 3] {
    [
        ("edit.transform.warp", json!({"style": "arc", "bend": 50})),
        ("edit.transform", json!({"matrix": [1, 0, 0, 1, 0, 15]})),
        ("edit.transform.flipVertical", json!({})),
    ]
}

/// Runs each command on a fresh document: it changes the pixels and keeps the locks, or is refused and changes nothing.
fn check(selection: bool, locks: &Value, runs: bool) {
    for (id, p) in commands() {
        let mut s = session(selection, locks.clone());
        let st = s.active().unwrap();
        let (layer, before, steps) = (st.active_layer.unwrap(), st.doc.clone(), st.history.past_len());
        assert_eq!(locked_for_transform(&before, layer), !runs, "{id} {locks}: the box asks the same rule");
        let result = s.execute(id, p);
        let st = s.active().unwrap();
        if runs {
            result.unwrap_or_else(|e| panic!("{id} {locks} selection {selection}: {e}"));
            assert_eq!(st.history.past_len(), steps + 1, "{id} {locks}: one History step");
            assert!(st.doc.layer(layer).unwrap().locks == before.layer(layer).unwrap().locks, "{id}: the lock stays on");
        } else {
            let err = result.unwrap_err().to_string();
            assert!(err.contains("locked"), "{id} {locks}: {err}");
            assert!(st.doc == before && st.history.past_len() == steps, "{id} {locks}: nothing changed");
        }
    }
}

#[test]
fn with_a_selection_the_image_pixels_lock_decides() {
    check(true, &json!({"position": true}), true);
    check(true, &json!({"transparency": true}), true);
    check(true, &json!({"pixels": true}), false);
    check(true, &json!({"all": true}), false);
}

#[test]
fn without_a_selection_the_position_lock_decides() {
    check(false, &json!({"position": true}), false);
    check(false, &json!({"pixels": true}), true);
    check(false, &json!({"all": true}), false);
}

/// A linked vector mask's path moves whole whatever is selected, so with one the layer doesn't keep its place and
/// Lock position refuses as well; an unlinked one stays where it is.
#[test]
fn a_linked_vector_mask_keeps_the_position_lock_in_force_with_a_selection() {
    let mask = |linked: bool| {
        let path = photocraft_doc::Path::new(vec![photocraft_doc::Subpath::polygon(&[(30.0, 30.0), (50.0, 30.0), (50.0, 50.0), (30.0, 50.0)])]);
        photocraft_doc::VectorMask { linked, ..photocraft_doc::VectorMask::new(path) }
    };
    for (linked, locks, runs) in [
        (true, json!({"position": true}), false),
        (true, json!({"pixels": true}), false),
        (true, json!({"all": true}), false),
        (true, json!({}), true),
        (false, json!({"position": true}), true),
        (false, json!({"pixels": true}), false),
    ] {
        for (id, p) in commands() {
            let mut s = session(true, json!({}));
            s.edit("vector mask", |doc, active| {
                doc.layer_mut(active.unwrap()).unwrap().vector_mask = Some(mask(linked));
                Ok(())
            })
            .unwrap();
            s.execute("layer.setProps", json!({ "locks": locks.clone() })).unwrap();
            let st = s.active().unwrap();
            let (layer, before) = (st.active_layer.unwrap(), st.doc.clone());
            assert_eq!(locked_for_transform(&before, layer), !runs, "{id} linked {linked} {locks}: the box asks the same rule");
            let result = s.execute(id, p);
            if runs {
                result.unwrap_or_else(|e| panic!("{id} linked {linked} {locks}: {e}"));
            } else {
                assert!(result.unwrap_err().to_string().contains("locked"), "{id} linked {linked} {locks}");
                assert!(s.active().unwrap().doc == before, "{id} linked {linked} {locks}: nothing changed");
            }
        }
    }
}

/// A group moves whole, so a selection doesn't let a position-locked layer inside it move.
#[test]
fn a_selection_does_not_free_a_position_locked_layer_in_a_transformed_group() {
    let mut s = session(true, json!({"position": true}));
    let group = LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.execute("layer.select", json!({"layer": group.0})).unwrap();
    let before = s.active().unwrap().doc.clone();
    assert!(locked_for_transform(&before, group));
    assert!(s.execute("edit.transform", json!({"matrix": [1, 0, 0, 1, 0, 15]})).is_err());
    assert!(s.active().unwrap().doc == before);
}

/// Type moves whole whatever is selected, so its position lock still refuses it.
#[test]
fn a_selection_does_not_free_a_position_locked_type_layer() {
    let mut s = session(true, json!({}));
    s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hi", "size": 20})).unwrap();
    s.execute("layer.setProps", json!({"locks": {"position": true}})).unwrap();
    let before = s.active().unwrap().doc.clone();
    assert!(s.execute("edit.transform", json!({"matrix": [1, 0, 0, 1, 0, 15]})).is_err());
    assert!(s.active().unwrap().doc == before);
}
