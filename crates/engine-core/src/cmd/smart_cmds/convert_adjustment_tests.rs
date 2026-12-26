//! #30215: Convert to Smart Object (and Convert for Smart Filters, which runs the same code) wraps an adjustment
//! layer, although it draws nothing by itself. The contents get the canvas size, and the picture below shows
//! unadjusted, as measured in the reference application.

use photocraft_doc::{Document, Layer, LayerContent, LayerId, SmartSource};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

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

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

fn contents(s: &Session, layer: &Layer) -> Document {
    let LayerContent::Smart(sm) = &layer.content else { panic!("expected a smart object") };
    let SmartSource::Embedded { file_name, bytes } = &sm.source else { panic!("expected embedded contents") };
    let inner = super::super::decode_source(file_name, bytes).unwrap();
    assert_eq!(inner.size, s.active().unwrap().doc.size, "contents of the canvas size");
    inner
}

#[test]
fn an_adjustment_layer_converts_with_its_settings_inside() {
    for command in ["layer.smartObjects.convertToSmartObject", "filter.convertForSmartFilters"] {
        let mut s = picture();
        let below = flat(&s);
        s.execute("layer.newAdjustmentLayer.threshold", json!({"level": 90})).unwrap();
        let id = active(&s);
        assert_ne!(flat(&s), below, "the adjustment changes the picture");
        // An empty layer above, to tell the adjustment's place from the top of the stack.
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("layer.select", json!({"layer": id.0})).unwrap();
        let st = s.active().unwrap();
        let (before, states) = (st.doc.layers.clone(), st.history.past_len());
        let place = before.iter().position(|l| l.id == id).unwrap();

        s.execute(command, json!({})).unwrap();
        let st = s.active().unwrap();
        assert_eq!((st.history.past_len(), st.history.undo_label()), (states + 1, Some("Convert to Smart Object")));
        assert_eq!(st.doc.layers.len(), before.len());
        let smart = &st.doc.layers[place];
        assert_eq!((st.active_layer, &smart.name), (Some(smart.id), &before[place].name));
        let inner = contents(&s, smart);
        let [layer] = &inner.layers[..] else { panic!("expected one layer inside") };
        assert_eq!((&layer.name, &layer.content), (&before[place].name, &before[place].content));
        assert!(photocraft_compose::render(&inner, inner.bounds()).px.iter().all(|p| p[3] == 0.0), "nothing below it to change");
        assert_eq!(flat(&s), below);

        assert!(s.undo());
        assert!(s.active().unwrap().doc.layers == before, "undo brings the adjustment layer back");
    }
}

/// Several clipped layers convert to one clipped smart object: a clipped layer above them keeps its base.
#[test]
fn clipped_adjustments_convert_to_one_clipped_smart_object() {
    let mut s = picture();
    let below = flat(&s);
    let ids = ["invert", "threshold"].map(|kind| {
        s.execute(&format!("layer.newAdjustmentLayer.{kind}"), json!({})).unwrap();
        active(&s)
    });
    s.edit("clip", |doc, _| {
        ids.iter().for_each(|id| doc.layer_mut(*id).unwrap().clipped = true);
        Ok(())
    })
    .unwrap();
    crate::layer_multi_cmds::set_selection(&mut s, ids.to_vec(), Some(ids[1]), None).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let smart = s.active().unwrap().doc.layer(active(&s)).unwrap();
    assert!(smart.clipped);
    let inner = contents(&s, smart);
    assert_eq!(inner.layers.iter().map(|l| (l.id, l.clipped)).collect::<Vec<_>>(), ids.map(|id| (id, false)));
    assert_eq!(flat(&s), below);
}
