//! #30004: Flatten All Layer Effects leaves a clipping base with effects as it is.

use photocraft_doc::{Layer, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const FLATTEN: &str = "file.scripts.flattenAllLayerEffects";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// A new layer above the active one with this rectangle.
fn painted(s: &mut Session, r: Rect, color: [f32; 4]) -> LayerId {
    run(s, "layer.new.layer", json!({}));
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(r, &color);
        Ok(())
    })
    .unwrap();
    id
}

/// A red base at 10,10 to 70,70 with a 4 px blue outside stroke, and a yellow layer over everything that is
/// clipped to it; in a group or not.
fn session(grouped: bool) -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": 80, "height": 80, "background": "white"}));
    let base = painted(&mut s, Rect::new(10, 10, 70, 70), [1.0, 0.0, 0.0, 1.0]);
    run(&mut s, "layer.layerStyle.stroke", json!({"size": 4, "position": "outside", "color": "#0000ff"}));
    if grouped {
        run(&mut s, "layer.groupLayers", json!({}));
        run(&mut s, "layer.select", json!({"layer": base.0}));
    }
    let clipped = painted(&mut s, Rect::new(0, 0, 80, 80), [1.0, 1.0, 0.0, 1.0]);
    run(&mut s, "layer.createClippingMask", json!({}));
    assert!(layer(&s, clipped).clipped);
    (s, base, clipped)
}

fn layer(s: &Session, id: LayerId) -> &Layer {
    s.active().unwrap().doc.layer(id).unwrap()
}

fn shown(s: &Session) -> Vec<[f32; 4]> {
    let doc = &s.active().unwrap().doc;
    photocraft_compose::render(doc, doc.bounds()).px.clone()
}

#[test]
fn a_base_keeps_its_stroke_and_the_picture_stays() {
    for grouped in [false, true] {
        let (mut s, base, _) = session(grouped);
        let (before, count, old) = (shown(&s), s.active().unwrap().doc.layer_count(), layer(&s, base).clone());
        assert_eq!(before[80 * 40 + 72], [0.0, 0.0, 1.0, 1.0], "the stroke is over the clipped layer");
        let steps = s.active().unwrap().history.past_len();

        assert_eq!(run(&mut s, FLATTEN, json!({})), json!({"flattened": 0, "skipped": 1}), "in a group: {grouped}");
        assert!(shown(&s) == before);
        assert_eq!(s.active().unwrap().doc.layer_count(), count);
        assert!(layer(&s, base).effects == old.effects && layer(&s, base).content == old.content);
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "the step is added all the same");
    }
}

#[test]
fn a_clipped_layer_and_a_layer_with_nothing_clipped_to_it_are_flattened() {
    let (mut s, base, clipped) = session(false);
    run(&mut s, "layer.select", json!({"layer": clipped.0}));
    run(&mut s, "layer.layerStyle.stroke", json!({"size": 2, "position": "inside", "color": "#000000"}));
    let alone = painted(&mut s, Rect::new(30, 30, 40, 40), [0.0, 1.0, 0.0, 1.0]);
    run(&mut s, "layer.layerStyle.stroke", json!({"size": 2, "position": "outside", "color": "#000000"}));
    let before = shown(&s);

    assert_eq!(run(&mut s, FLATTEN, json!({}))["flattened"], 2);
    assert!(layer(&s, clipped).clipped && layer(&s, clipped).effects.items.is_empty());
    assert!(layer(&s, alone).effects.items.is_empty());
    assert!(!layer(&s, base).effects.items.is_empty());
    let off = shown(&s).iter().zip(&before).flat_map(|(p, q)| (0..4).map(move |c| (p[c] - q[c]).abs())).fold(0.0f32, f32::max);
    assert!(off < 0.01, "the picture changed by {off}");
}

/// Not measured: with the clipped layer hidden the base is flattened as before.
#[test]
fn a_base_with_only_hidden_layers_clipped_to_it_is_flattened() {
    let (mut s, base, clipped) = session(false);
    run(&mut s, "layer.setProps", json!({"layer": clipped.0, "visible": false}));
    assert_eq!(run(&mut s, FLATTEN, json!({})), json!({"flattened": 1, "skipped": 0}));
    assert!(layer(&s, base).effects.items.is_empty());
}
