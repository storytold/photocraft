//! Layer › Smart Filter › Add Filter Mask puts a mask back after it was deleted (#30607).

use photocraft_doc::{LayerContent, SmartObject};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const ADD: &str = "layer.smartFilter.addFilterMask";
const DELETE: &str = "layer.smartFilter.deleteFilterMask";

/// A 48 × 32 document whose active layer is a blurred smart object without a filter mask.
fn unmasked() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("Paint", |doc, _| {
        doc.layers.last_mut().unwrap().surface_mut().unwrap().fill_rect(Rect::new(8, 8, 32, 16), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 4})).unwrap();
    if s.is_enabled(DELETE) {
        s.execute(DELETE, json!({})).unwrap();
    }
    s
}

fn smart(s: &Session) -> &SmartObject {
    let st = s.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Smart(smart) => smart,
        _ => panic!("a smart object"),
    }
}

fn flat(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().unwrap().doc).into_px()
}

/// The filter mask's value at `x`, in the middle row.
fn mask_at(s: &Session, x: i32) -> f32 {
    smart(s).filter_mask.as_ref().unwrap().surface.pixel(x, 16)[0]
}

#[test]
fn the_selection_becomes_the_mask_and_is_dropped() {
    let mut s = unmasked();
    let filtered = flat(&s);
    s.execute("select.rect", json!({"x": 24, "y": 0, "width": 24, "height": 32})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    s.execute(ADD, json!({})).unwrap();
    assert_eq!([mask_at(&s, 0), mask_at(&s, 23), mask_at(&s, 24), mask_at(&s, 47)], [0.0, 0.0, 1.0, 1.0]);
    assert!(s.active().unwrap().doc.selection.is_none());
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Add Filter Mask"));
    let at = |x: usize| 16 * 48 + x;
    let masked = flat(&s);
    assert_ne!(masked[at(7)], filtered[at(7)], "the filter no longer shows left of the mask");
    assert_eq!(masked[at(41)], filtered[at(41)], "it still shows inside it");

    s.execute("edit.undo", json!({})).unwrap();
    assert!(smart(&s).filter_mask.is_none());
    assert!(s.active().unwrap().doc.selection.is_some(), "one undo brings the selection back too");
    assert_eq!(flat(&s), filtered);
}

#[test]
fn without_a_selection_the_mask_is_white_and_the_picture_stays() {
    let mut s = unmasked();
    let before = flat(&s);
    s.execute(ADD, json!({})).unwrap();
    assert_eq!([mask_at(&s, 0), mask_at(&s, 47)], [1.0, 1.0]);
    assert_eq!(flat(&s), before);
}

#[test]
fn it_needs_a_smart_object_with_filters_and_no_filter_mask() {
    let mut s = unmasked();
    assert!(s.is_enabled(ADD) && !s.is_enabled(DELETE));
    let layer = s.active().unwrap().active_layer.unwrap().0;
    s.execute(ADD, json!({"layer": layer})).unwrap();
    assert!(!s.is_enabled(ADD) && s.is_enabled(DELETE));
    assert!(s.execute(ADD, json!({})).is_err(), "it never replaces a mask");
    s.execute("layer.smartFilter.clearSmartFilters", json!({})).unwrap();
    assert!(!s.is_enabled(ADD), "no smart filters");
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(!s.is_enabled(ADD), "not a smart object");
}

/// A visible filter this build can't render keeps its effect only in the cached pixels, so a new render would lose it.
#[test]
fn a_filter_that_cannot_be_rendered_greys_it() {
    let mut s = unmasked();
    let id = s.active().unwrap().active_layer.unwrap();
    let set = |s: &mut Session, edit: fn(&mut photocraft_doc::SmartFilter)| {
        s.edit("Filter", |doc, _| {
            let LayerContent::Smart(smart) = &mut doc.layer_mut(id).unwrap().content else { panic!("a smart object") };
            edit(&mut smart.smart_filters[0]);
            Ok(())
        })
        .unwrap();
    };
    set(&mut s, |filter| filter.command = "filter.unknown".into());
    assert!(!s.is_enabled(ADD));
    let error = s.execute(ADD, json!({})).unwrap_err().to_string();
    assert!(error.contains("is not supported"), "{error}");
    set(&mut s, |filter| filter.visible = false);
    assert!(s.is_enabled(ADD), "a hidden one has no effect to lose");
}

#[test]
fn a_named_layer_gets_the_mask_instead_of_the_active_one() {
    let mut s = unmasked();
    let named = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.duplicate", json!({})).unwrap();
    let active = s.active().unwrap().active_layer.unwrap();
    assert_ne!(named, active);
    s.execute(ADD, json!({"layer": named.0})).unwrap();
    assert!(smart(&s).filter_mask.is_none(), "the active layer keeps none");
    s.execute("layer.select", json!({"layer": named.0})).unwrap();
    assert!(smart(&s).filter_mask.is_some());
}

/// Lock All keeps the smart object without a mask, as it keeps an existing one (#30610). Partial locks don't.
#[test]
fn lock_all_greys_it_and_partial_locks_do_not() {
    let mut s = unmasked();
    let id = s.active().unwrap().active_layer.unwrap();
    let lock = |s: &mut Session, all: bool| {
        s.edit("Lock", |doc, _| {
            let locks = &mut doc.layer_mut(id).unwrap().locks;
            (locks.all, locks.pixels, locks.position, locks.transparency) = (all, !all, !all, !all);
            Ok(())
        })
        .unwrap();
    };
    lock(&mut s, true);
    assert!(!s.is_enabled(ADD));
    let steps = s.active().unwrap().history.past_len();
    for params in [json!({}), json!({"layer": id.0})] {
        let error = s.execute(ADD, params).unwrap_err().to_string();
        assert!(error.contains("Lock All"), "{error}");
    }
    // Only the named layer's lock counts, not the active layer's.
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(s.disabled_reason_with(ADD, &json!({"layer": id.0})).is_some_and(|why| why.contains("Lock All")));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    assert!(smart(&s).filter_mask.is_none());

    lock(&mut s, false);
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(s.is_enabled_with(ADD, &json!({"layer": id.0})) && !s.is_enabled(ADD));
    s.execute(ADD, json!({"layer": id.0})).unwrap();
}
