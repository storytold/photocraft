//! #30866: deleting one artboard with its contents is named Delete Artboard in the history. Everything else
//! `layer.delete` removes keeps its name.

use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn session() -> Session {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": 64, "height": 64, "background": "white"}));
    s
}

/// A new artboard with a layer in it, as (board, layer).
fn board(s: &mut Session) -> (LayerId, LayerId) {
    let board = LayerId(run(s, "layer.new.artboard", json!({"rect": [0, 0, 32, 32]}))["layer"].as_u64().unwrap());
    let layer = LayerId(run(s, "layer.new.layer", json!({}))["layer"].as_u64().unwrap());
    let doc = &s.active().unwrap().doc;
    assert!(doc.layer(board).unwrap().artboard().is_some() && doc.in_artboard(layer), "the layer is on the board");
    (board, layer)
}

fn has(s: &Session, id: LayerId) -> bool {
    s.active().unwrap().doc.layer(id).is_some()
}

/// The name of the one step `delete` adds.
fn step(s: &mut Session, params: Value) -> String {
    let before = s.active().unwrap().history.entries().len();
    run(s, "layer.delete", params);
    let entries = s.active().unwrap().history.entries();
    assert_eq!(entries.len(), before + 1, "one step");
    entries.last().unwrap().clone()
}

#[test]
fn one_artboard_with_its_contents_is_delete_artboard_and_undo_brings_it_back() {
    let mut s = session();
    let (board, layer) = board(&mut s);
    assert_eq!(step(&mut s, json!({"layer": board.0})), "Delete Artboard");
    assert!(!has(&s, board) && !has(&s, layer));
    run(&mut s, "edit.undo", json!({}));
    assert!(has(&s, board) && has(&s, layer));

    run(&mut s, "layer.select", json!({"layer": board.0}));
    assert_eq!(step(&mut s, json!({})), "Delete Artboard", "the selected artboard");
}

#[test]
fn a_group_and_a_layer_keep_their_names_also_on_an_artboard() {
    let mut s = session();
    let (_, layer) = board(&mut s);
    run(&mut s, "layer.groupLayers", json!({}));
    let group = s.active().unwrap().active_layer.unwrap();
    assert_ne!(group, layer);
    assert_eq!(step(&mut s, json!({"layer": layer.0})), "Delete Layer");
    assert_eq!(step(&mut s, json!({"layer": group.0})), "Delete Group");
}

#[test]
fn several_artboards_and_the_artboard_alone_keep_their_names() {
    let mut s = session();
    let (first, layer) = board(&mut s);
    let (second, _) = board(&mut s);
    assert_eq!(step(&mut s, json!({"layer": first.0, "groupOnly": true})), "Delete Group");
    assert!(!has(&s, first) && has(&s, layer), "its contents stay");
    run(&mut s, "edit.undo", json!({}));

    run(&mut s, "layer.select", json!({"layers": [first.0, second.0]}));
    assert_eq!(step(&mut s, json!({})), "Delete Layers");
}
