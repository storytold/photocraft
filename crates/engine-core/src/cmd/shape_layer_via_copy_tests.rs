//! Layer Via Copy with a selection on a shape layer copies the whole shape (#27743).

use crate::Session;
use photocraft_doc::{Layer, LayerContent, LayerId};
use serde_json::json;

/// A document with one active rectangle shape layer and a selection inside the rectangle.
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    let made = s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 30, 30], "fill": "#ff0000"})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    s.execute("select.rect", json!({"x": 15, "y": 15, "width": 10, "height": 10})).unwrap();
    (s, id)
}

fn layer(s: &Session, id: LayerId) -> &Layer {
    s.active().unwrap().doc.layer(id).unwrap()
}

#[test]
fn copies_the_whole_shape_above_and_keeps_the_selection() {
    let (mut s, id) = session();
    let name = layer(&s, id).name.clone();
    let selection = s.active().unwrap().doc.selection.as_ref().map(|m| m.content_bounds());
    let before = s.active().unwrap().history.entries().len();
    let copy = LayerId(s.execute("layer.new.layerViaCopy", json!({})).unwrap()["layer"].as_u64().unwrap());
    let d = s.active().unwrap();
    assert_eq!(d.active_layer, Some(copy));
    assert_eq!(d.doc.selection.as_ref().map(|m| m.content_bounds()), selection);
    assert_eq!(d.history.entries().len(), before + 1);
    assert_eq!(d.history.entries().last().map(String::as_str), Some("Shape Layer Via Copy"));
    let ids: Vec<LayerId> = d.doc.layers.iter().map(|l| l.id).collect();
    assert_eq!(ids.iter().position(|l| *l == copy), ids.iter().position(|l| *l == id).map(|i| i + 1));
    assert_eq!(layer(&s, copy).name, format!("{name} copy"));
    assert!(matches!(layer(&s, copy).content, LayerContent::Shape(_)));
    assert_eq!(layer(&s, copy).surface().unwrap().content_bounds(), layer(&s, id).surface().unwrap().content_bounds());
}

#[test]
fn pixels_parameter_still_lifts_the_selected_pixels() {
    let (mut s, _) = session();
    let copy = LayerId(s.execute("layer.new.layerViaCopy", json!({"pixels": true})).unwrap()["layer"].as_u64().unwrap());
    assert!(matches!(layer(&s, copy).content, LayerContent::Raster(_)));
    assert!(s.active().unwrap().doc.selection.is_none());
}
