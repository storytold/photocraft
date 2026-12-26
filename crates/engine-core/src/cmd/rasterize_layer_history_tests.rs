//! #27749: Layer › Rasterize › Layer adds one history state named "Rasterize Layer" on a shape or a
//! type layer, and the layer's effects stay live. The commands for one kind and Rasterize ›
//! All Layers keep their names; several selected layers (not measured) keep "Rasterize".

use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::Session;

fn id_of(r: Value) -> LayerId {
    LayerId(r["layer"].as_u64().unwrap())
}

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s
}

/// Rasterize › Layer on the active layer: (states added, the last state's name, pixel layer, effects still there).
fn rasterize_layer(s: &mut Session, id: LayerId) -> (usize, String, bool, bool) {
    let before = s.active().unwrap().history.entries().len();
    s.execute("layer.rasterize.layer", json!({})).unwrap();
    let d = s.active().unwrap();
    let layer = d.doc.layer(id).unwrap();
    let added = d.history.entries().len() - before;
    (added, d.history.undo_label().unwrap_or_default().to_owned(), matches!(layer.content, LayerContent::Raster(_)), !layer.effects.items.is_empty())
}

#[test]
fn a_shape_layer_with_a_stroke_effect_gets_one_rasterize_layer_state() {
    let mut s = session();
    let shape = id_of(s.execute("shape.create", json!({"kind": "ellipse", "rect": [4, 4, 40, 30]})).unwrap());
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside"})).unwrap();
    assert_eq!(rasterize_layer(&mut s, shape), (1, "Rasterize Layer".into(), true, true));
}

#[test]
fn a_type_layer_with_a_drop_shadow_gets_rasterize_layer_too() {
    let mut s = session();
    let text = id_of(s.execute("type.create", json!({"text": "Hi", "size": 24, "x": 4, "y": 30})).unwrap());
    s.execute("layer.layerStyle.dropShadow", json!({"distance": 4, "size": 2})).unwrap();
    assert_eq!(rasterize_layer(&mut s, text), (1, "Rasterize Layer".into(), true, true));
}

#[test]
fn the_other_rasterize_commands_keep_their_names() {
    let mut s = session();
    s.execute("type.create", json!({"text": "Hi", "size": 24, "x": 4, "y": 30})).unwrap();
    s.execute("layer.rasterize.type", json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Rasterize Type"));
    s.execute("shape.create", json!({"kind": "rect", "rect": [4, 4, 20, 20]})).unwrap();
    s.execute("layer.rasterize.allLayers", json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Rasterize All Layers"));
    // Two selected layers: not measured, so the name stays "Rasterize".
    let a = id_of(s.execute("shape.create", json!({"kind": "rect", "rect": [30, 30, 50, 50]})).unwrap());
    let b = id_of(s.execute("shape.create", json!({"kind": "ellipse", "rect": [10, 40, 30, 60]})).unwrap());
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    s.execute("layer.select", json!({"layer": b.0, "mode": "add"})).unwrap();
    s.execute("layer.rasterize.layer", json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Rasterize"));
}
