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

/// Two smart objects: `a` has a blur under a mask made from a selection, `b` (above it) has a blur and the white mask its
/// first filter brought.
fn two_smart_objects() -> (Session, LayerId, LayerId) {
    let (mut s, a) = smart_session("rgb", 8);
    s.execute("select.rect", json!({"x": 10, "y": 6, "width": 12, "height": 10})).unwrap();
    s.execute(BLUR, json!({"radius": 3})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let b = s.active().unwrap().active_layer.unwrap();
    s.edit("setup", |doc, _| {
        let fmt = doc.pixel_format();
        let color = photocraft_raster::from_rgba(&fmt, [0.0, 1.0, 0.0, 1.0]);
        doc.layer_mut(b).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 30, 20), &color);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let b = s.active().unwrap().active_layer.unwrap();
    s.execute(BLUR, json!({"radius": 2})).unwrap();
    (s, a, b)
}

#[test]
fn dragging_all_filters_brings_the_source_mask_over_the_untouched_white_one() {
    for copy in [false, true] {
        let (mut s, a, b) = two_smart_objects();
        let from_a = mask(&s, a).unwrap();
        assert_eq!(from_a.value(2, 2), 0.0, "a's mask comes from the selection");
        assert_eq!(mask(&s, b).unwrap().value(2, 2), 1.0, "b has the white mask");
        s.execute("layer.smartFilter.transfer", json!({"from": a.0, "to": b.0, "copy": copy})).unwrap();
        assert_eq!(filters(&s, b), 2, "copy {copy}");
        assert_eq!(mask(&s, b), Some(from_a.clone()), "copy {copy}: the dragged mask replaces the white one");
        assert_eq!(mask(&s, a).is_some(), copy, "copy {copy}: a move takes the mask from the source");
        s.undo();
        assert_eq!(filters(&s, b), 1);
        assert_eq!(mask(&s, b).unwrap().value(2, 2), 1.0, "undo brings the white mask back");
        assert_eq!(mask(&s, a), Some(from_a), "undo gives the source its mask back");
    }
}

#[test]
fn dragging_all_filters_keeps_a_target_mask_the_user_touched() {
    // Disabled.
    let (mut s, a, b) = two_smart_objects();
    s.execute("layer.smartFilter.disableFilterMask", json!({"layer": b.0, "enabled": false})).unwrap();
    let kept = mask(&s, b).unwrap();
    assert!(!kept.enabled);
    s.execute("layer.smartFilter.transfer", json!({"from": a.0, "to": b.0})).unwrap();
    assert_eq!(mask(&s, b), Some(kept), "a disabled mask is kept");
    assert!(mask(&s, a).is_none());

    // Made from a selection.
    let (mut s, a, b) = two_smart_objects();
    s.execute("layer.smartFilter.deleteFilterMask", json!({"layer": b.0})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 8})).unwrap();
    s.execute("filter.noise.addNoise", json!({"amount": 5, "distribution": "uniform"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    let kept = mask(&s, b).expect("the selection made a mask");
    s.execute("layer.smartFilter.transfer", json!({"from": a.0, "to": b.0})).unwrap();
    assert_eq!(mask(&s, b), Some(kept), "a mask made from a selection is kept");
}

/// A sparse 16-bit mask whose default is 65500 of 65535: slightly gray, so it limits the filters of the object it is on.
fn slightly_gray_mask() -> LayerMask {
    let format = photocraft_color::PixelFormat::GRAY8.with_sample(photocraft_color::SampleType::U16);
    LayerMask { surface: photocraft_raster::Surface::with_default(format, &[65500.0 / 65535.0]), ..LayerMask::reveal_all() }
}

#[test]
fn dragging_all_filters_keeps_a_target_mask_that_is_only_almost_white() {
    for copy in [false, true] {
        let (mut s, a) = smart_session("rgb", 16);
        s.execute("select.rect", json!({"x": 10, "y": 6, "width": 12, "height": 10})).unwrap();
        s.execute(BLUR, json!({"radius": 3})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let b = s.active().unwrap().active_layer.unwrap();
        s.edit("setup", |doc, _| {
            let fmt = doc.pixel_format();
            let color = photocraft_raster::from_rgba(&fmt, [0.0, 1.0, 0.0, 1.0]);
            doc.layer_mut(b).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 30, 20), &color);
            Ok(())
        })
        .unwrap();
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let b = s.active().unwrap().active_layer.unwrap();
        s.execute(BLUR, json!({"radius": 2})).unwrap();
        let gray = slightly_gray_mask();
        assert_eq!(gray.surface.tile_count(), 0);
        s.edit("gray mask", |doc, _| {
            let LayerContent::Smart(sm) = &mut doc.layer_mut(b).unwrap().content else { panic!("not a smart object") };
            sm.filter_mask = Some(gray.clone());
            Ok(())
        })
        .unwrap();
        assert!(mask(&s, a).is_some_and(|m| m.value(2, 2) == 0.0), "a's mask comes from the selection");
        s.execute("layer.smartFilter.transfer", json!({"from": a.0, "to": b.0, "copy": copy})).unwrap();
        assert_eq!(filters(&s, b), 2, "copy {copy}");
        assert_eq!(mask(&s, b), Some(gray), "copy {copy}: the almost white mask stays");
    }
}

#[test]
fn dragging_one_filter_leaves_the_target_mask_alone() {
    let (mut s, a, b) = two_smart_objects();
    let white = mask(&s, b).unwrap();
    s.execute("layer.smartFilter.transfer", json!({"from": a.0, "to": b.0, "filter": 0, "copy": true})).unwrap();
    assert_eq!(filters(&s, b), 2);
    assert_eq!(mask(&s, b), Some(white));
}

#[test]
fn psd_export_of_a_stack_mode_object_warns_only_about_a_mask_it_cannot_carry() {
    for case in ["white", "selection", "black"] {
        let (mut s, id) = smart_session("rgb", 8);
        s.execute("layer.smartObjects.stackMode.mean", json!({})).unwrap();
        if case == "selection" {
            s.execute("select.rect", json!({"x": 10, "y": 6, "width": 12, "height": 10})).unwrap();
        }
        s.execute(BLUR, json!({"radius": 3})).unwrap();
        if case == "black" {
            s.edit("setup", |doc, _| {
                let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("not a smart object") };
                sm.filter_mask = Some(LayerMask::hide_all());
                Ok(())
            })
            .unwrap();
        }
        let exported = photocraft_io::export(&s.active().unwrap().doc, "test.psd", &Default::default()).unwrap();
        let warned = exported.warnings.iter().any(|w| w.contains("smart filter mask was not written"));
        assert_eq!(warned, case != "white", "{case}: {:?}", exported.warnings);
        if case == "white" {
            let reopened = photocraft_io::import("test.psd", &exported.bytes).unwrap().document;
            let kept = reopened.walk().into_iter().find_map(|(_, _, l)| match &l.content {
                LayerContent::Smart(sm) => sm.filter_mask.clone(),
                _ => None,
            });
            assert_eq!(kept, mask(&s, id), "the white mask comes back from the switches");
        }
    }
}
