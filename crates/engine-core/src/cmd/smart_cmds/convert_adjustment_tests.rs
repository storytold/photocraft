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
    let inner = super::super::decode_source(file_name, bytes, None).unwrap();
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

/// Adds a pixel layer filling `rect`.
fn add_pixels(s: &mut Session, rect: Rect, color: [f32; 4], clipped: bool) -> LayerId {
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        l.clipped = clipped;
        l.surface_mut().unwrap().fill_rect(rect, &color);
        Ok(())
    })
    .unwrap();
    active(s)
}

fn convert_selected(s: &mut Session, ids: [LayerId; 2]) -> crate::Result<serde_json::Value> {
    crate::layer_multi_cmds::set_selection(s, ids.to_vec(), Some(ids[1]), None).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({}))
}

/// Layers clipped to one base convert to a smart object clipped to it, so neither they nor a clipped layer above
/// spill past the base. Layers clipped to different bases have no such base: their smart object stays unclipped.
#[test]
fn layers_clipped_to_one_base_convert_to_a_clipped_smart_object() {
    let mut s = picture();
    let a = add_pixels(&mut s, Rect::new(0, 0, 20, 20), [0.0, 1.0, 0.0, 1.0], true);
    let b = add_pixels(&mut s, Rect::new(30, 20, 60, 40), [0.0, 0.0, 1.0, 1.0], true);
    add_pixels(&mut s, Rect::new(0, 15, 64, 18), [1.0, 1.0, 0.0, 1.0], true);
    let before = flat(&s);
    convert_selected(&mut s, [a, b]).unwrap();
    assert!(s.active().unwrap().doc.layer(active(&s)).unwrap().clipped);
    assert_eq!(flat(&s), before);

    assert!(s.undo());
    add_pixels(&mut s, Rect::new(44, 0, 60, 10), [1.0, 0.0, 1.0, 1.0], false);
    let other = add_pixels(&mut s, Rect::new(40, 0, 64, 5), [0.0, 1.0, 1.0, 1.0], true);
    convert_selected(&mut s, [a, other]).unwrap();
    assert!(!s.active().unwrap().doc.layer(active(&s)).unwrap().clipped);
}

/// The compositor refuses a region this large with an empty buffer. That is not an empty selection: an empty smart
/// object must not replace the pixels.
#[test]
fn an_adjustment_with_pixels_too_far_away_to_render_is_refused() {
    let mut s = picture();
    let far = add_pixels(&mut s, Rect::new(1_000_000, 1_000_000, 1_000_002, 1_000_002), [1.0; 4], false);
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let ids = [far, active(&s)];
    let before = s.active().unwrap().doc.layers.clone();
    assert!(convert_selected(&mut s, ids).is_err());
    assert!(s.active().unwrap().doc.layers == before);
}
