//! #30215: Convert to Smart Object (and Convert for Smart Filters, which runs the same code) wraps an adjustment
//! layer, although it draws nothing by itself. The contents get the canvas size, and the picture below shows
//! unadjusted, as measured in the reference application.

use photocraft_doc::{LayerContent, SmartSource};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const CONVERT: &str = "layer.smartObjects.convertToSmartObject";

/// A document with a red pixel layer on its Background.
fn picture() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 8, 40, 30), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

fn flat(s: &Session) -> Vec<[f32; 4]> {
    let doc = &s.active().unwrap().doc;
    photocraft_compose::render(doc, doc.bounds()).px.to_vec()
}

#[test]
fn an_adjustment_layer_converts_with_its_settings_inside() {
    let mut s = picture();
    let below = flat(&s);
    s.execute("layer.newAdjustmentLayer.threshold", json!({"level": 90})).unwrap();
    let st = s.active().unwrap();
    let (original, order, states) = (st.doc.layer(st.active_layer.unwrap()).unwrap().clone(), st.doc.layers.len(), st.history.past_len());
    assert_ne!(flat(&s), below, "the adjustment changes the picture");

    s.execute(CONVERT, json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!((st.history.past_len(), st.history.undo_label()), (states + 1, Some("Convert to Smart Object")));
    assert_eq!(st.doc.layers.len(), order);
    let top = st.doc.layers.last().unwrap();
    assert_eq!((st.active_layer, &top.name), (Some(top.id), &original.name));
    let LayerContent::Smart(sm) = &top.content else { panic!("expected a smart object") };
    let SmartSource::Embedded { file_name, bytes } = &sm.source else { panic!("expected embedded contents") };
    let inner = super::super::decode_source(file_name, bytes).unwrap();
    assert_eq!(inner.size, st.doc.size);
    let [layer] = &inner.layers[..] else { panic!("expected one layer inside") };
    assert_eq!((&layer.name, format!("{:?}", layer.content)), (&original.name, format!("{:?}", original.content)));
    assert_eq!(flat(&s), below, "inside, the adjustment has nothing below it to change");

    s.execute("edit.undo", json!({})).unwrap();
    let back = s.active().unwrap().doc.layer(original.id).expect("undo brings the adjustment layer back");
    assert_eq!(format!("{:?}", back.content), format!("{:?}", original.content));
}

#[test]
fn an_empty_pixel_layer_is_still_refused() {
    let mut s = picture();
    s.execute("layer.new.layer", json!({})).unwrap();
    let states = s.active().unwrap().history.past_len();
    let err = s.execute(CONVERT, json!({})).unwrap_err().to_string();
    assert!(err.contains("the layer is empty"), "{err}");
    assert_eq!(s.active().unwrap().history.past_len(), states);
}
