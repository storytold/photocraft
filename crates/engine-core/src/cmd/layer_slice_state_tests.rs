//! #30565: Layer > New Layer Based Slice is greyed whenever the selection holds a group or an
//! artboard and is enabled for one adjustment layer. Not measured, so unchanged: the slice an
//! adjustment layer gets, adjustment layers inside a multi-layer selection, and every other case
//! (Background, no active layer, a layer that already has a slice, locked slices).

use super::*;

const SLICE: &str = "layer.newLayerBasedSlice";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    s
}

fn raster(s: &mut Session, name: &str, r: Rect) -> LayerId {
    s.edit("paint", |doc, active| {
        let mut l = Layer::raster(name, doc.pixel_format());
        l.surface_mut().unwrap().fill_rect(r, &[1.0; 4]);
        let id = doc.insert_above(None, l);
        *active = Some(id);
        Ok(id)
    })
    .unwrap()
}

fn select(s: &mut Session, ids: &[LayerId]) {
    for (i, id) in ids.iter().enumerate() {
        let mode = if i == 0 { "replace" } else { "add" };
        s.execute("layer.select", json!({"layer": id.0, "mode": mode})).unwrap();
    }
}

fn adjustment(s: &mut Session) -> LayerId {
    s.execute("layer.newAdjustmentLayer.hueSaturation", json!({})).unwrap();
    s.active().unwrap().active_layer.unwrap()
}

fn group(s: &mut Session, ids: &[LayerId]) -> LayerId {
    select(s, ids);
    LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap())
}

#[test]
fn greyed_with_a_group_or_an_artboard_selected() {
    let mut s = session();
    let a = raster(&mut s, "a", Rect::new(1, 2, 6, 8));
    let b = raster(&mut s, "b", Rect::new(10, 4, 17, 12));
    let c = raster(&mut s, "c", Rect::new(20, 4, 27, 12));
    assert!(s.is_enabled(SLICE), "a plain layer is enabled");
    let g = group(&mut s, &[a, b]);

    select(&mut s, &[g]);
    assert!(!s.is_enabled(SLICE), "the group alone");
    assert!(s.disabled_reason(SLICE).is_some());
    select(&mut s, &[c, g]);
    assert!(!s.is_enabled(SLICE), "a group among several selected layers, the group active");
    select(&mut s, &[g, c]);
    assert!(!s.is_enabled(SLICE), "a group among several selected layers, a layer active");
    let before = s.active().unwrap().doc.slices.list.len();
    assert!(matches!(s.execute(SLICE, json!({})), Err(EngineError::Disabled(..))));
    assert_eq!(s.active().unwrap().doc.slices.list.len(), before);

    s.execute("layer.new.artboard", json!({"rect": [0, 0, 20, 20], "name": "Board"})).unwrap();
    let board = s.active().unwrap().active_layer.unwrap();
    assert!(!s.is_enabled(SLICE), "the artboard alone");
    select(&mut s, &[c, board]);
    assert!(!s.is_enabled(SLICE), "an artboard among several selected layers");
}

#[test]
fn enabled_for_one_adjustment_layer_and_it_makes_a_slice_or_says_why() {
    let mut s = session();
    raster(&mut s, "a", Rect::new(1, 2, 6, 8));
    let adj = adjustment(&mut s);
    assert!(s.is_enabled(SLICE), "one adjustment layer: {:?}", s.disabled_reason(SLICE));
    let slices = s.active().unwrap().doc.slices.list.len();
    let steps = s.active().unwrap().history.past_len();
    match s.execute(SLICE, json!({})) {
        Ok(_) => assert_eq!(s.active().unwrap().doc.slices.list.iter().filter(|sl| sl.layer == Some(adj)).count(), 1),
        Err(e) => {
            assert!(!e.to_string().is_empty());
            assert_eq!(s.active().unwrap().doc.slices.list.len(), slices);
            assert_eq!(s.active().unwrap().history.past_len(), steps);
        }
    }
}

/// Cases the issue marks "not measured" or leaves out: they behave as before the fix.
#[test]
fn unchanged_cases_keep_today_s_behaviour() {
    let mut s = session();
    let a = raster(&mut s, "a", Rect::new(1, 2, 6, 8));
    let b = raster(&mut s, "b", Rect::new(10, 4, 17, 12));
    let adj = adjustment(&mut s);

    // An adjustment layer among several selected layers.
    select(&mut s, &[a, adj]);
    assert!(!s.is_enabled(SLICE), "adjustment layer active with another selected: greyed as before");
    select(&mut s, &[adj, a]);
    assert!(s.is_enabled(SLICE), "a raster layer active with an adjustment layer selected: enabled as before");

    // Plain layers and several of them.
    select(&mut s, &[a]);
    assert!(s.is_enabled(SLICE));
    select(&mut s, &[a, b]);
    assert!(s.is_enabled(SLICE));

    // A layer that already has a slice.
    select(&mut s, &[a]);
    s.execute(SLICE, json!({})).unwrap();
    assert!(!s.is_enabled(SLICE), "already sliced");
    select(&mut s, &[b]);
    assert!(s.is_enabled(SLICE));

    // Locked slices.
    s.execute("view.lockSlices", json!({"on": true})).unwrap();
    assert!(!s.is_enabled(SLICE), "slices locked");
    s.execute("view.lockSlices", json!({"on": false})).unwrap();

    // The Background.
    let bg = s.active().unwrap().doc.background().unwrap().id;
    select(&mut s, &[bg]);
    assert!(!s.is_enabled(SLICE), "Background");

    // No active layer.
    s.edit("clear", |_, active| {
        *active = None;
        Ok(())
    })
    .unwrap();
    s.execute("layer.select", json!({"mode": "none"})).ok();
    assert!(!s.is_enabled(SLICE), "no active layer");
}

#[test]
fn no_document_is_greyed() {
    let s = crate::session();
    assert!(!s.is_enabled(SLICE));
}
