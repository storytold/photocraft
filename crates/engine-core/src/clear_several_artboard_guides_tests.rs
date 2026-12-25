//! #30848: Clear Selected Artboard Guides clears the guides of every selected artboard in one step.

use photocraft_doc::LayerId;
use serde_json::json;

use crate::Session;

/// Guides at 10 on the first artboard, at 45 between the two and at 60 on the second.
const GUIDES: [f64; 3] = [10.0, 45.0, 60.0];

/// A document with two artboards side by side, each holding a layer: the boards and the layers.
fn session() -> (Session, [LayerId; 2], [LayerId; 2]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 90, "height": 50})).unwrap();
    let pairs = [0, 50].map(|x| {
        let board = s.execute("layer.new.artboard", json!({"rect": [x, 0, 40, 50]})).unwrap()["layer"].as_u64().unwrap();
        let layer = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        assert_eq!(s.active().unwrap().doc.artboard_of(LayerId(layer)), Some(LayerId(board)));
        (LayerId(board), LayerId(layer))
    });
    s.edit("guides", |doc, _| {
        doc.guides.vertical = GUIDES.to_vec();
        Ok(())
    })
    .unwrap();
    (s, pairs.map(|p| p.0), pairs.map(|p| p.1))
}

/// Selects `layers`, clears, and returns the guides left. The command adds one step.
fn clear(s: &mut Session, layers: &[LayerId]) -> Vec<f64> {
    crate::layer_multi_cmds::set_selection(s, layers.to_vec(), layers.last().copied(), layers.last().copied()).unwrap();
    let past = s.active().unwrap().history.past_len();
    s.execute("view.clearSelectedArtboardGuides", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!((st.history.past_len(), st.history.undo_label()), (past + 1, Some("Clear Selected Artboard Guides")));
    st.doc.guides.vertical.clone()
}

#[test]
fn every_selected_artboard_loses_its_guides_in_one_step() {
    for (which, left) in [(vec![0], vec![45.0, 60.0]), (vec![1], vec![10.0, 45.0]), (vec![0, 1], vec![45.0]), (vec![1, 0], vec![45.0])] {
        for inside in [false, true] {
            let (mut s, boards, layers) = session();
            let selected: Vec<LayerId> = which.iter().map(|&i| if inside { layers[i] } else { boards[i] }).collect();
            assert_eq!(clear(&mut s, &selected), left, "artboards {which:?}, their layers selected: {inside}");
            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(s.active().unwrap().doc.guides.vertical, GUIDES);
        }
    }
}

#[test]
fn a_layer_outside_the_artboards_may_be_the_active_one() {
    let (mut s, boards, _) = session();
    let outside = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("move out", |doc, _| {
        let layer = doc.remove(outside).unwrap();
        doc.insert_above(None, layer);
        Ok(())
    })
    .unwrap();
    assert_eq!(s.active().unwrap().doc.artboard_of(outside), None);
    assert_eq!(clear(&mut s, &[boards[0], outside]), [45.0, 60.0]);
}

#[test]
fn the_step_comes_when_only_another_artboard_has_guides() {
    let (mut s, boards, _) = session();
    assert_eq!(clear(&mut s, &boards[..1]), [45.0, 60.0]);
    assert_eq!(clear(&mut s, &boards[..1]), [45.0, 60.0]);
}
