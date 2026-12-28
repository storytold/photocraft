//! #30608: the first smart filter added to a smart object without a selection brings a white filter mask, as in the
//! reference application, so Delete Filter Mask and Disable Filter Mask are enabled right away. With a selection the
//! mask still comes from the selection. A further filter never brings back a mask the user deleted (not measured: it
//! keeps today's behaviour, no mask), and one that has a mask shares it.

use photocraft_doc::{LayerContent, LayerId, LayerMask};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const DELETE: &str = "layer.smartFilter.deleteFilterMask";
const DISABLE: &str = "layer.smartFilter.disableFilterMask";
const BLUR: &str = "filter.blur.gaussianBlur";

/// A `mode`/`depth` document whose active layer is a smart object made from one painted layer.
fn smart_session(mode: &str, depth: u32) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32, "mode": mode, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("setup", |doc, _| {
        let fmt = doc.pixel_format();
        let color = photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]);
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(8, 8, 28, 24), &color);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    (s, id)
}

fn mask(s: &Session, id: LayerId) -> Option<LayerMask> {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm.filter_mask.clone(),
        _ => panic!("not a smart object"),
    }
}

fn filters(s: &Session, id: LayerId) -> usize {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm.smart_filters.len(),
        _ => panic!("not a smart object"),
    }
}

fn flat(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().unwrap().doc).into_px()
}

#[test]
fn the_first_filter_without_a_selection_brings_a_white_mask_that_matches_the_document() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("grayscale", 8), ("grayscale", 16)] {
        let (mut s, id) = smart_session(mode, depth);
        assert!(mask(&s, id).is_none());
        assert!(!s.is_enabled(DELETE) && !s.is_enabled(DISABLE));
        let steps = s.active().unwrap().history.entries().len();
        s.execute(BLUR, json!({"radius": 3})).unwrap();
        let state = s.active().unwrap();
        assert_eq!(state.history.entries().len(), steps + 1, "{mode} {depth}: one history state");
        let m = mask(&s, id).unwrap_or_else(|| panic!("{mode} {depth}: the first filter brings a mask"));
        assert!(m.enabled && m.linked, "{mode} {depth}");
        assert_eq!(m.surface.format().sample, state.doc.depth, "{mode} {depth}: the mask has the document's depth");
        assert_eq!(m.surface.tile_count(), 0, "{mode} {depth}: white and sparse");
        for (x, y) in [(0, 0), (47, 31), (20, 15)] {
            assert_eq!(m.value(x, y), 1.0, "{mode} {depth} at {x},{y}");
        }
        assert!(s.is_enabled(DELETE) && s.is_enabled(DISABLE), "{mode} {depth}");

        // The picture is the same as without the mask.
        let with_mask = flat(&s);
        s.execute(DELETE, json!({})).unwrap();
        assert!(mask(&s, id).is_none());
        assert_eq!(flat(&s), with_mask, "{mode} {depth}");

        // One undo takes the filter and its mask away together; redo brings both back.
        s.undo();
        s.undo();
        assert_eq!(filters(&s, id), 0, "{mode} {depth}");
        assert!(mask(&s, id).is_none());
        s.redo();
        assert_eq!((filters(&s, id), mask(&s, id).is_some()), (1, true), "{mode} {depth}");
    }
}

#[test]
fn a_selection_still_makes_the_mask() {
    let (mut s, id) = smart_session("rgb", 8);
    s.execute("select.rect", json!({"x": 10, "y": 6, "width": 12, "height": 10})).unwrap();
    s.execute(BLUR, json!({"radius": 3})).unwrap();
    let m = mask(&s, id).unwrap();
    assert_eq!(m.value(12, 8), 1.0);
    assert_eq!(m.value(2, 2), 0.0, "outside the selection the filter does not apply");
}

#[test]
fn a_further_filter_does_not_bring_back_a_deleted_mask() {
    let (mut s, id) = smart_session("rgb", 8);
    s.execute(BLUR, json!({"radius": 3})).unwrap();
    // `ifPresent`: the same steps run on a tree that does not add the white mask, where there is nothing to delete.
    s.execute(DELETE, json!({"ifPresent": true})).unwrap();
    assert!(mask(&s, id).is_none());
    s.execute("filter.noise.addNoise", json!({"amount": 5, "distribution": "uniform"})).unwrap();
    assert_eq!(filters(&s, id), 2);
    assert!(mask(&s, id).is_none(), "not measured: keeps today's behaviour, no mask");
    assert!(!s.is_enabled(DELETE));
}

#[test]
fn a_further_filter_shares_the_mask_the_first_one_brought() {
    let (mut s, id) = smart_session("rgb", 8);
    s.execute(BLUR, json!({"radius": 3})).unwrap();
    s.execute(DISABLE, json!({"enabled": false})).unwrap();
    s.execute("filter.noise.addNoise", json!({"amount": 5, "distribution": "uniform"})).unwrap();
    assert_eq!(filters(&s, id), 2);
    let m = mask(&s, id).unwrap();
    assert!(!m.enabled, "the existing mask is kept as the user left it, not replaced");
}

#[test]
fn a_further_filter_keeps_the_mask_made_from_a_selection() {
    let (mut s, id) = smart_session("rgb", 8);
    s.execute("select.rect", json!({"x": 10, "y": 6, "width": 12, "height": 10})).unwrap();
    s.execute(BLUR, json!({"radius": 3})).unwrap();
    s.execute(DISABLE, json!({"enabled": false})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("filter.noise.addNoise", json!({"amount": 5, "distribution": "uniform"})).unwrap();
    assert_eq!(filters(&s, id), 2);
    let m = mask(&s, id).unwrap();
    assert!(!m.enabled);
    assert_eq!(m.surface.sample_channel(2, 2, 0), 0.0, "still the selection's mask");
}

#[test]
fn psd_round_trip_keeps_the_white_mask_and_the_picture() {
    let (mut s, id) = smart_session("rgb", 8);
    s.execute(BLUR, json!({"radius": 3})).unwrap();
    let doc = &s.active().unwrap().doc;
    let exported = photocraft_io::export(doc, "test.psd", &Default::default()).unwrap();
    let reopened = photocraft_io::import("test.psd", &exported.bytes).unwrap().document;
    let again = photocraft_io::export(&reopened, "test.psd", &Default::default()).unwrap();
    let reopened_again = photocraft_io::import("test.psd", &again.bytes).unwrap().document;
    let mask_of = |d: &photocraft_doc::Document| {
        d.walk().into_iter().find_map(|(_, _, l)| if let LayerContent::Smart(sm) = &l.content { Some(sm.filter_mask.clone()) } else { None }).flatten()
    };
    let kept = mask_of(&reopened).expect("the white mask is kept (#10956 drops only an enabled, unlinked white mask)");
    assert!(kept.enabled && kept.linked);
    for (x, y) in [(0, 0), (47, 31), (20, 15)] {
        assert_eq!(kept.value(x, y), 1.0, "white at {x},{y}");
    }
    let smart = |d: &photocraft_doc::Document| {
        d.walk()
            .into_iter()
            .find_map(|(_, _, l)| if let LayerContent::Smart(sm) = &l.content { Some((sm.smart_filters.len(), sm.filter_mask.is_some())) } else { None })
    };
    let first = smart(&reopened);
    assert_eq!(first.map(|f| f.0), Some(1), "the filter is kept");
    assert_eq!(first, smart(&reopened_again), "a second round trip changes nothing");
    let original = photocraft_compose::flatten(doc).into_px();
    assert_eq!(original, photocraft_compose::flatten(&reopened).into_px(), "the first round trip keeps the picture");
    assert_eq!(photocraft_compose::flatten(&reopened).into_px(), photocraft_compose::flatten(&reopened_again).into_px());
    let _ = id;
}
