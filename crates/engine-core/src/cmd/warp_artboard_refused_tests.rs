//! #25371: `edit.transform.warp` refuses an artboard selected alone, as it does a group, with no History step and no
//! layer changed. One layer inside the artboard keeps warping.

use super::*;

const WARP: &str = "edit.transform.warp";

fn arc() -> Value {
    json!({"style": "arc", "bend": 50})
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn states(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// A document with one filled pixel layer inside a new artboard; returns the session, the layer and the artboard.
fn artboard_with_layer() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 500, "height": 500})).unwrap();
    let layer = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("fill", |doc, _| {
        let surface = doc.layer_mut(layer).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surface.format(), [1.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(100, 100, 300, 300), &px);
        Ok(())
    })
    .unwrap();
    s.execute("layer.select", json!({"layer": layer.0})).unwrap();
    let board = LayerId(s.execute("layer.new.artboardFromLayers", json!({})).unwrap()["layer"].as_u64().unwrap());
    assert!(doc(&s).layer(board).is_some_and(|l| l.artboard().is_some()), "the new layer is an artboard");
    (s, layer, board)
}

#[test]
fn an_artboard_selected_alone_is_refused() {
    let (mut s, _, board) = artboard_with_layer();
    s.execute("layer.select", json!({"layer": board.0})).unwrap();
    let (before, states_before) = (doc(&s).clone(), states(&s));
    assert!(s.disabled_reason(WARP).is_some(), "the command stays enabled");
    let reply = s.execute(WARP, arc());
    assert!(reply.is_err(), "the warp ran, {reply:?}");
    assert!(*doc(&s) == before, "nothing changed");
    assert_eq!(states(&s), states_before, "no History state");
}

#[test]
fn a_layer_inside_the_artboard_keeps_warping() {
    let (mut s, layer, _) = artboard_with_layer();
    s.execute("layer.select", json!({"layer": layer.0})).unwrap();
    let (before, states_before) = (doc(&s).clone(), states(&s));
    s.execute(WARP, arc()).unwrap();
    assert!(doc(&s).layer(layer) != before.layer(layer), "the layer warped");
    assert_eq!(states(&s), states_before + 1, "one History state");
}
