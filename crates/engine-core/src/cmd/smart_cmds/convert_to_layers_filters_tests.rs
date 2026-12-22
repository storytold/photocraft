//! #18469: Convert to Layers on a smart object with smart filters keeps them when `retainFilters` asks to (the
//! reference application's Yes): the filters are baked into the pixels and the composite stays the same. Without the
//! parameter, or with it false (No), they are dropped as before; so they are when the contents are several layers.

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

/// A document whose active layer is a smart object made from `layers` painted layers, blurred by a smart filter.
fn blurred_smart_object(layers: usize) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32})).unwrap();
    let mut ids = Vec::new();
    for i in 0..layers {
        s.execute("layer.new.layer", json!({})).unwrap();
        ids.extend(s.active().unwrap().active_layer);
        let x = 8 + 16 * i as i32;
        s.edit("setup", |doc, _| {
            doc.layers.last_mut().unwrap().surface_mut().unwrap().fill_rect(Rect::new(x, 8, 12, 16), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    }
    let top = ids.last().copied();
    crate::layer_multi_cmds::set_selection(&mut s, ids, top, None).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 4})).unwrap();
    s
}

fn flat(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().unwrap().doc).into_px()
}

fn max_diff(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter().zip(b).flat_map(|(p, q)| (0..4).map(move |c| (p[c] - q[c]).abs())).fold(0.0, f32::max)
}

/// Whether any layer of the active document still holds a smart object.
fn any_smart(s: &Session) -> bool {
    s.active().unwrap().doc.walk().into_iter().any(|(_, _, l)| matches!(l.content, LayerContent::Smart(_)))
}

fn convert(s: &mut Session, params: Value) -> Value {
    s.execute("layer.smartObjects.convertToLayers", params).unwrap()
}

#[test]
fn keeping_the_filters_bakes_them_and_the_composite_stays() {
    let mut s = blurred_smart_object(1);
    let before = flat(&s);
    let out = convert(&mut s, json!({"retainFilters": true}));
    assert!(!any_smart(&s), "no smart object, so no smart filters, is left");
    assert_eq!(out["discardedSmartFilters"], json!(0));
    assert!(max_diff(&flat(&s), &before) < 2.0 / 255.0, "the blur is in the pixels");
    s.undo();
    assert!(any_smart(&s), "one undo brings the smart object back");
}

#[test]
fn without_the_answer_or_with_no_the_filters_are_dropped() {
    for params in [json!({}), json!({"retainFilters": false})] {
        let mut s = blurred_smart_object(1);
        let before = flat(&s);
        let out = convert(&mut s, params.clone());
        assert_eq!(out["discardedSmartFilters"], json!(1), "{params}");
        assert!(max_diff(&flat(&s), &before) > 0.1, "{params}: the blur is gone");
    }
}

/// Several layers can't keep the filters: they are not baked but dropped, as the reference does, and the command
/// converts instead of refusing.
#[test]
fn several_layers_refuse_to_keep_the_filters_and_change_nothing() {
    let mut s = blurred_smart_object(2);
    let patterns = s.active().unwrap().doc.patterns.len();
    let out = convert(&mut s, json!({"retainFilters": true}));
    assert!(!any_smart(&s), "converted");
    assert_eq!(out["discardedSmartFilters"], json!(1), "the filters are dropped, not refused");
    assert_eq!(s.active().unwrap().doc.patterns.len(), patterns);
}

/// A smart object made from one group has the group as its only top-level layer: it unpacks into the group
/// and its layers rather than being flattened into one pixel layer.
#[test]
fn a_group_based_smart_object_unpacks_into_its_group() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("setup", |doc, _| {
        doc.layers.last_mut().unwrap().surface_mut().unwrap().fill_rect(Rect::new(8, 8, 12, 16), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 4})).unwrap();
    let out = convert(&mut s, json!({"retainFilters": true}));
    assert_eq!(out["group"], json!(true), "the group comes back");
    assert_eq!(out["discardedSmartFilters"], json!(1));
    assert!(!any_smart(&s));
    let doc = &s.active().unwrap().doc;
    assert!(doc.walk().into_iter().any(|(_, _, l)| l.is_group()), "the group is not flattened");
}

#[test]
fn hidden_filters_are_reported_as_discarded_when_kept() {
    let mut s = blurred_smart_object(1);
    s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": false})).unwrap();
    let before = flat(&s);
    let out = convert(&mut s, json!({"retainFilters": true}));
    assert_eq!(out["discardedSmartFilters"], json!(1));
    assert!(max_diff(&flat(&s), &before) < 2.0 / 255.0, "the hidden filter was not in the look");
}

#[test]
fn a_retain_filters_that_is_not_a_boolean_is_refused() {
    for value in [json!("true"), json!(1)] {
        let mut s = blurred_smart_object(1);
        let error = s.execute("layer.smartObjects.convertToLayers", json!({"retainFilters": value})).unwrap_err();
        assert!(error.to_string().contains("retainFilters"), "{error}");
        assert!(any_smart(&s), "nothing changed");
    }
}
