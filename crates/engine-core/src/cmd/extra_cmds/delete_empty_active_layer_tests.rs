//! #30027: when Delete All Empty Layers removes the active layer, the nearest layer below it that stays becomes
//! active. Layer > Delete > Hidden Layers keeps its own rule for the active layer.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const DELETE_EMPTY: &str = "file.scripts.deleteAllEmptyLayers";
const DELETE_HIDDEN: &str = "layer.delete.hiddenLayers";

/// A transparent document holding one layer per entry of `layers`, from the bottom up: `(name, filled)`. The layer
/// named `active` is made active; the ids come back in the same order.
fn document(layers: &[(&str, bool)], active: &str) -> (Session, Vec<LayerId>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "transparent"})).unwrap();
    let mut ids = Vec::new();
    for (name, filled) in layers {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        if *filled {
            s.edit("paint", |doc, _| {
                doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(2, 2, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
        }
        ids.push(id);
    }
    s.edit("test setup", |doc, _| {
        doc.layers.retain(|l| ids.contains(&l.id));
        Ok(())
    })
    .unwrap();
    let pick = layers.iter().position(|(name, _)| *name == active).and_then(|i| ids.get(i)).unwrap();
    s.execute("layer.select", json!({"layer": pick.0})).unwrap();
    (s, ids)
}

fn active(s: &Session) -> Option<LayerId> {
    s.active().unwrap().active_layer
}

fn has(s: &Session, id: LayerId) -> bool {
    s.active().unwrap().doc.layer(id).is_some()
}

#[test]
fn the_layer_below_the_deleted_active_layer_becomes_active() {
    // From the bottom: P a, E mid (active), P b.
    let (mut s, ids) = document(&[("P a", true), ("E mid", false), ("P b", true)], "E mid");
    s.execute(DELETE_EMPTY, json!({})).unwrap();
    assert!(!has(&s, ids[1]));
    assert_eq!(active(&s), Some(ids[0]), "P a, the layer below the deleted one");
}

#[test]
fn a_deleted_layer_below_it_is_passed_over() {
    // From the bottom: P a, E low, E mid (active), P b.
    let (mut s, ids) = document(&[("P a", true), ("E low", false), ("E mid", false), ("P b", true)], "E mid");
    s.execute(DELETE_EMPTY, json!({})).unwrap();
    assert!(!has(&s, ids[1]) && !has(&s, ids[2]));
    assert_eq!(active(&s), Some(ids[0]));
}

#[test]
fn an_empty_top_layer_hands_over_to_the_layer_below() {
    let (mut s, ids) = document(&[("P keep", true), ("E top", false)], "E top");
    s.execute(DELETE_EMPTY, json!({})).unwrap();
    assert_eq!(active(&s), Some(ids[0]));
}

#[test]
fn a_kept_active_layer_stays_active() {
    let (mut s, ids) = document(&[("P a", true), ("E mid", false), ("P b", true)], "P a");
    s.execute(DELETE_EMPTY, json!({})).unwrap();
    assert_eq!(active(&s), Some(ids[0]));
}

#[test]
fn with_nothing_left_below_the_topmost_layer_becomes_active() {
    // From the bottom: E bottom (active), P a, P b.
    let (mut s, ids) = document(&[("E bottom", false), ("P a", true), ("P b", true)], "E bottom");
    s.execute(DELETE_EMPTY, json!({})).unwrap();
    assert!(!has(&s, ids[0]));
    assert_eq!(active(&s), Some(ids[2]));
}

#[test]
fn hidden_layers_keep_their_own_rule() {
    // From the bottom: P a, H mid (hidden, active), P b.
    let (mut s, ids) = document(&[("P a", true), ("H mid", true), ("P b", true)], "H mid");
    s.edit("hide", |doc, _| {
        doc.layer_mut(ids[1]).unwrap().visible = false;
        Ok(())
    })
    .unwrap();
    s.execute(DELETE_HIDDEN, json!({})).unwrap();
    assert!(!has(&s, ids[1]));
    assert_eq!(active(&s), Some(ids[0]));
}
