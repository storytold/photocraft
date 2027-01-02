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
fn enabled_for_one_adjustment_layer_which_then_reports_it_is_empty() {
    let mut s = session();
    raster(&mut s, "a", Rect::new(1, 2, 6, 8));
    let adj = adjustment(&mut s);
    assert!(s.is_enabled(SLICE), "one adjustment layer: {:?}", s.disabled_reason(SLICE));
    let slices = s.active().unwrap().doc.slices.list.len();
    let steps = s.active().unwrap().history.past_len();
    let e = s.execute(SLICE, json!({})).unwrap_err();
    assert!(matches!(&e, EngineError::Other(m) if m == "Could not create a layer based slice because the layer is empty"), "{e:?}");
    assert!(!s.active().unwrap().doc.slices.list.iter().any(|sl| sl.layer == Some(adj)));
    assert_eq!(s.active().unwrap().doc.slices.list.len(), slices);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

/// A call naming its layer slices that layer only, so a group elsewhere in the selection doesn't
/// refuse it; the menu (no params) stays greyed.
#[test]
fn a_named_layer_is_sliced_with_a_group_also_selected() {
    let mut s = session();
    let a = raster(&mut s, "a", Rect::new(1, 2, 6, 8));
    let b = raster(&mut s, "b", Rect::new(10, 4, 17, 12));
    let c = raster(&mut s, "c", Rect::new(20, 4, 27, 12));
    let g = group(&mut s, &[a, b]);
    select(&mut s, &[g, c]);
    assert!(!s.is_enabled(SLICE), "the menu, with a group selected");
    assert!(s.is_enabled_with(SLICE, &json!({"layer": c.0})), "{:?}", s.disabled_reason_with(SLICE, &json!({"layer": c.0})));
    s.execute(SLICE, json!({"layer": c.0})).unwrap();
    let slices = &s.active().unwrap().doc.slices.list;
    assert_eq!(slices.len(), 1);
    assert_eq!(slices[0].layer, Some(c));
    assert_eq!(slices[0].rect, Rect::new(20, 4, 27, 12));
    // Naming the group itself is still refused.
    assert!(matches!(s.execute(SLICE, json!({"layer": g.0})), Err(EngineError::Disabled(..))));
}

/// The adjustment layer's refusal comes before dispatch drops a floating piece, so the piece stays
/// floating and no Move step is added.
#[test]
fn a_refused_adjustment_layer_leaves_a_floating_piece_floating() {
    let mut s = session();
    let a = raster(&mut s, "a", Rect::new(1, 2, 6, 8));
    let adj = adjustment(&mut s);
    select(&mut s, &[a]);
    s.execute("select.rect", json!({"x": 1, "y": 2, "width": 5, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 3})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    let e = s.execute(SLICE, json!({"layer": adj.0})).unwrap_err();
    assert!(matches!(&e, EngineError::Other(m) if m == "Could not create a layer based slice because the layer is empty"), "{e:?}");
    let st = s.active().unwrap();
    assert!(st.floating.is_some(), "the piece dropped");
    assert!(std::sync::Arc::ptr_eq(&before, &st.doc), "the document changed");
    assert_eq!(st.history.past_len(), steps, "a step was recorded");
}

/// An adjustment layer named by the call but outside a multi-layer selection is judged alone, as the
/// call runs it: enabled, then the same empty-layer error as one selected adjustment layer.
#[test]
fn a_named_adjustment_layer_outside_the_selection_is_judged_alone() {
    let mut s = session();
    let adj = adjustment(&mut s);
    let a = raster(&mut s, "a", Rect::new(1, 2, 6, 8));
    let b = raster(&mut s, "b", Rect::new(10, 4, 17, 12));
    select(&mut s, &[a, b]);
    let named = json!({"layer": adj.0});
    assert!(s.is_enabled_with(SLICE, &named), "{:?}", s.disabled_reason_with(SLICE, &named));
    let e = s.execute(SLICE, named).unwrap_err();
    assert!(matches!(&e, EngineError::Other(m) if m == "Could not create a layer based slice because the layer is empty"), "{e:?}");
    // Named inside the multi-layer selection, it keeps the refusal.
    select(&mut s, &[a, adj]);
    assert!(!s.is_enabled_with(SLICE, &json!({"layer": adj.0})), "adjustment layer inside a multi-layer selection");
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

/// Review of #33703: naming a layer the document doesn't have reports that id with the document's
/// layers, through `start` (which skips execute's missing-layer check) as through `execute`.
#[test]
fn a_named_missing_layer_reports_the_missing_id() {
    let mut s = session();
    raster(&mut s, "a", Rect::new(1, 2, 6, 8));
    let call = json!({"layer": 999_999});
    let Err(e) = s.start(SLICE, call.clone()) else { panic!("the layer is missing") };
    assert!(matches!(&e, EngineError::UnknownLayer { id, .. } if *id == LayerId(999_999)), "start: {e:?}");
    let e = s.execute(SLICE, call).unwrap_err();
    assert!(matches!(&e, EngineError::UnknownLayer { id, .. } if *id == LayerId(999_999)), "execute: {e:?}");
}

/// The missing id is reported also with a group or an artboard in the selection or active; only a
/// locked slice set still greys it.
#[test]
fn a_named_missing_layer_reports_the_missing_id_with_a_group_selected() {
    let mut s = session();
    let a = raster(&mut s, "a", Rect::new(1, 2, 6, 8));
    let b = raster(&mut s, "b", Rect::new(10, 4, 17, 12));
    let c = raster(&mut s, "c", Rect::new(20, 4, 27, 12));
    let g = group(&mut s, &[a, b]);
    let call = json!({"layer": 999_999});
    for sel in [vec![g], vec![c, g], vec![g, c]] {
        select(&mut s, &sel);
        assert!(s.is_enabled_with(SLICE, &call), "{sel:?}: {:?}", s.disabled_reason_with(SLICE, &call));
        let Err(e) = s.start(SLICE, call.clone()) else { panic!("the layer is missing") };
        assert!(matches!(&e, EngineError::UnknownLayer { id, .. } if *id == LayerId(999_999)), "start: {e:?}");
        let e = s.execute(SLICE, call.clone()).unwrap_err();
        assert!(matches!(&e, EngineError::UnknownLayer { id, .. } if *id == LayerId(999_999)), "execute: {e:?}");
    }
    s.execute("view.lockSlices", json!({"on": true})).unwrap();
    assert!(!s.is_enabled_with(SLICE, &call), "slices locked");
}

/// `"layer": null` names the active layer, which the command then slices alone: a group elsewhere in
/// the selection doesn't refuse it, and an active group does.
#[test]
fn a_null_layer_is_judged_on_the_active_layer_alone() {
    let mut s = session();
    let a = raster(&mut s, "a", Rect::new(1, 2, 6, 8));
    let b = raster(&mut s, "b", Rect::new(10, 4, 17, 12));
    let c = raster(&mut s, "c", Rect::new(20, 4, 27, 12));
    let g = group(&mut s, &[a, b]);
    let call = json!({"layer": null});
    select(&mut s, &[g, c]);
    assert!(s.is_enabled_with(SLICE, &call), "{:?}", s.disabled_reason_with(SLICE, &call));
    s.execute(SLICE, call.clone()).unwrap();
    let slices = &s.active().unwrap().doc.slices.list;
    assert_eq!(slices.len(), 1);
    assert_eq!(slices[0].layer, Some(c));
    select(&mut s, &[c, g]);
    assert!(!s.is_enabled_with(SLICE, &call), "the group is active");
    assert!(matches!(s.execute(SLICE, call), Err(EngineError::Disabled(..))));
}

/// A Frame Tool container is stored as a group but isn't refused as one: it gets a slice from its
/// content, by the menu and by a call naming it.
#[test]
fn a_frame_with_content_keeps_its_layer_based_slice() {
    let mut s = session();
    let shape = s.execute("shape.create", json!({"kind": "rectangle", "rect": [1, 1, 8, 8], "fill": "#123456"})).unwrap()["layer"].clone();
    let frame = LayerId(s.execute("layer.new.frame", json!({"x": 0, "y": 0, "width": 12, "height": 12, "layer": shape})).unwrap()["layer"].as_u64().unwrap());
    assert!(s.active().unwrap().doc.layer(frame).unwrap().frame.is_some());
    select(&mut s, &[frame]);
    assert!(s.is_enabled(SLICE), "{:?}", s.disabled_reason(SLICE));
    let named = json!({"layer": frame.0});
    assert!(s.is_enabled_with(SLICE, &named), "{:?}", s.disabled_reason_with(SLICE, &named));
    s.execute(SLICE, named).unwrap();
    let slices = &s.active().unwrap().doc.slices.list;
    assert_eq!(slices.len(), 1);
    assert_eq!(slices[0].layer, Some(frame));
    assert!(!slices[0].rect.is_empty());
}
