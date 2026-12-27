//! #30489: Layer > Delete > Layer is greyed and `layer.delete` refuses while a target has Lock All.

use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::{EngineError, Session};

const DELETE: &str = "layer.delete";

/// A Background with the layers "A" and "B" above it, "B" active.
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let a = made(&mut s, "layer.new.layer", json!({"name": "A"}));
    let b = made(&mut s, "layer.new.layer", json!({"name": "B"}));
    (s, a, b)
}

fn made(s: &mut Session, command: &str, params: Value) -> LayerId {
    LayerId(s.execute(command, params).unwrap()["layer"].as_u64().unwrap())
}

fn lock(s: &mut Session, layer: LayerId, name: &str) {
    s.execute("layer.setProps", json!({"layer": layer.0, "locks": {name: true}})).unwrap();
}

fn select(s: &mut Session, layers: &[LayerId]) {
    let ids: Vec<u64> = layers.iter().map(|l| l.0).collect();
    s.execute("layer.select", json!({"layers": ids})).unwrap();
}

/// `layer.delete` with `params` is not available, says that something is locked and changes nothing.
fn refused(s: &mut Session, params: Value) {
    let before = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    assert!(!s.is_enabled_with(DELETE, &params), "{params}");
    let e = s.execute(DELETE, params.clone()).unwrap_err();
    assert!(matches!(&e, EngineError::Disabled(_, why) if why.contains("is locked")), "{params}: {e}");
    let st = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&before.0, &st.doc), "{params}");
    assert_eq!(st.history.past_len(), before.1, "{params}");
}

/// `layer.delete` with `params` is available and removes `layer`.
fn deletes(s: &mut Session, params: Value, layer: LayerId) {
    assert!(s.is_enabled_with(DELETE, &params), "{params}");
    s.execute(DELETE, params.clone()).unwrap();
    assert!(s.active().unwrap().doc.layer(layer).is_none(), "{params}");
}

#[test]
fn lock_all_on_a_target_or_its_group_refuses_the_whole_delete() {
    let (mut s, a, b) = session();
    lock(&mut s, a, "all");
    // One of several: the unlocked one stays as well, whichever is active.
    for order in [[a, b], [b, a]] {
        select(&mut s, &order);
        refused(&mut s, json!({}));
    }
    select(&mut s, &[a]);
    refused(&mut s, json!({}));
    // A named layer is judged on its own locks, not on the selected one's.
    deletes(&mut s, json!({"layer": b.0}), b);
    let background = s.active().unwrap().doc.layers[0].id;
    select(&mut s, &[background]);
    refused(&mut s, json!({"layer": a.0}));

    // A group with Lock All, and the layer inside it.
    let (mut s, _, b) = session();
    let group = made(&mut s, "layer.groupLayers", json!({}));
    lock(&mut s, group, "all");
    refused(&mut s, json!({}));
    refused(&mut s, json!({"groupOnly": true}));
    select(&mut s, &[b]);
    refused(&mut s, json!({}));
}

#[test]
fn partial_locks_the_background_and_unmeasured_cases_are_deleted_as_before() {
    for name in ["transparency", "pixels", "position"] {
        let (mut s, _, b) = session();
        lock(&mut s, b, name);
        deletes(&mut s, json!({}), b);
    }
    let (mut s, ..) = session();
    let background = s.active().unwrap().doc.layers[0].id;
    select(&mut s, &[background]);
    deletes(&mut s, json!({}), background);

    // Not measured: an unlocked group that holds a locked layer, an artboard with Lock All, Quick Mask.
    let (mut s, _, b) = session();
    lock(&mut s, b, "all");
    let group = made(&mut s, "layer.new.group", json!({}));
    s.edit("nest", |doc, _| {
        let child = doc.remove(b).unwrap();
        doc.layer_mut(group).unwrap().children_mut().unwrap().push(child);
        Ok(())
    })
    .unwrap();
    deletes(&mut s, json!({"layer": group.0}), group);
    let (mut s, ..) = session();
    let board = made(&mut s, "layer.new.artboard", json!({"rect": [0, 0, 8, 8]}));
    lock(&mut s, board, "all");
    deletes(&mut s, json!({"layer": board.0}), board);
    let (mut s, _, b) = session();
    lock(&mut s, b, "all");
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    deletes(&mut s, json!({}), b);
}

/// The Type tool deletes its new layer when nothing was typed; started beside a layer in a locked group, that layer
/// sits in the group too. A script that makes and names such a layer is refused like any other.
#[test]
fn a_type_layer_still_being_made_in_a_locked_group_can_be_dropped() {
    let (mut s, _, b) = session();
    let group = made(&mut s, "layer.groupLayers", json!({}));
    lock(&mut s, group, "all");
    select(&mut s, &[b]);
    let text = made(&mut s, "type.create", json!({"text": "", "x": 1, "y": 4, "name": "Layer 1", "provisionalName": true}));
    assert!(s.active().unwrap().doc.effective_locks(text).all, "it is in the locked group");
    refused(&mut s, json!({}));
    refused(&mut s, json!({"layer": text.0}));
    s.type_tool_dropping_layer = Some(text);
    // Its own Lock All still counts.
    lock(&mut s, text, "all");
    refused(&mut s, json!({"layer": text.0}));
    s.execute("layer.setProps", json!({"layer": text.0, "locks": {"all": false}})).unwrap();
    // Named, it needs no active layer.
    s.active_mut().unwrap().set_active_layer(None);
    deletes(&mut s, json!({"layer": text.0}), text);
}
