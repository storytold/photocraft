//! Layer ▸ Smart Filter under Lock All (#30610). Disable / Enable Smart Filters and Delete Filter
//! Mask grey out, Clear Smart Filters stays enabled and does nothing, Disable Filter Mask works.

use super::*;

const DISABLE: &str = "layer.smartFilter.disableSmartFilters";
const DELETE_MASK: &str = "layer.smartFilter.deleteFilterMask";
const CLEAR: &str = "layer.smartFilter.clearSmartFilters";
const DISABLE_MASK: &str = "layer.smartFilter.disableFilterMask";

/// A smart object with one smart filter and its filter mask.
fn filtered_smart_object() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("setup", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 20, 16), &[0.8, 0.3, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = LayerId(s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.execute("select.all", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2.0})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    assert!(object(&s, id).filter_mask.is_some());
    (s, id)
}

fn object(s: &Session, id: LayerId) -> SmartObject {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm.clone(),
        _ => panic!("not a smart object"),
    }
}

fn lock_all_on(s: &mut Session, id: LayerId) {
    s.edit("lock", |doc, _| {
        doc.layer_mut(id).unwrap().locks.all = true;
        Ok(())
    })
    .unwrap();
}

fn states(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

#[test]
fn lock_all_keeps_the_smart_filters_but_not_the_filter_mask_eye() {
    let (mut s, id) = filtered_smart_object();
    lock_all_on(&mut s, id);
    let (doc, count) = (s.active().unwrap().doc.clone(), states(&s));

    // Named or not, and in both directions of the toggle.
    for (cmd, params) in [(DISABLE, json!({})), (DISABLE, json!({"enabled": true})), (DELETE_MASK, json!({})), (DELETE_MASK, json!({"ifPresent": true}))] {
        let mut named = params.clone();
        named["layer"] = json!(id.0);
        for p in [params, named] {
            let err = s.execute(cmd, p.clone()).unwrap_err().to_string();
            assert!(err.contains("Lock All"), "{cmd} {p}: {err}");
        }
    }
    assert!(!s.is_enabled(DISABLE) && !s.is_enabled(DELETE_MASK), "greyed");

    assert!(s.is_enabled(CLEAR));
    assert_eq!(s.execute(CLEAR, json!({})).unwrap()["changed"], false);
    assert_eq!(states(&s), count, "no history state");
    assert!(s.active().unwrap().doc == doc, "nothing changed");

    s.execute(DISABLE_MASK, json!({})).unwrap();
    assert!(!object(&s, id).filter_mask.unwrap().enabled);
    assert_eq!(states(&s), count + 1);
}

#[test]
fn a_call_naming_the_layer_is_judged_on_that_layers_lock() {
    let (mut s, id) = filtered_smart_object();
    lock_all_on(&mut s, id);
    // The active layer is a plain, unlocked one: only the named smart object's lock counts.
    s.execute("layer.new.layer", json!({})).unwrap();
    // Clear stays enabled under Lock All, judged on the named layer's filters and not on the active plain layer.
    assert!(s.is_enabled_with(CLEAR, &json!({"layer": id.0})));
    assert!(!s.is_enabled(CLEAR));
    let if_present = json!({"layer": id.0, "ifPresent": true});
    for (cmd, params) in [(DISABLE, json!({"layer": id.0})), (DELETE_MASK, json!({"layer": id.0})), (DELETE_MASK, if_present.clone())] {
        assert!(!s.is_enabled_with(cmd, &params), "{cmd} {params}");
        assert!(s.disabled_reason_with(cmd, &params).is_some_and(|why| why.contains("Lock All")), "{cmd} {params}");
    }
    s.edit("unlock", |doc, _| {
        doc.layer_mut(id).unwrap().locks.all = false;
        Ok(())
    })
    .unwrap();
    for (cmd, params) in [(DISABLE, json!({"layer": id.0})), (DELETE_MASK, json!({"layer": id.0})), (DELETE_MASK, if_present)] {
        assert!(s.is_enabled_with(cmd, &params), "{cmd} {params}");
    }
}

#[test]
fn a_refused_clear_keeps_a_floating_piece_and_records_no_step() {
    let (mut s, id) = filtered_smart_object();
    lock_all_on(&mut s, id);
    let (count, steps) = (states(&s), s.journal.len());
    s.execute(CLEAR, json!({})).unwrap();
    assert_eq!(s.journal.len(), steps, "a clear that changed nothing is not a step of a recorded action");

    // A moved piece floats over another layer: the clear leaves it floating, with no Move step.
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(2, 2, 12, 12), &[0.1, 0.9, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10})).unwrap();
    s.execute("select.float", json!({"dx": 6, "dy": 0})).unwrap();
    let (painted, count_floating) = (s.active().unwrap().doc.clone(), states(&s));
    assert!(count_floating > count);
    assert_eq!(s.execute(CLEAR, json!({"layer": id.0})).unwrap()["changed"], false);
    assert!(s.active().unwrap().floating.is_some(), "the piece is still floating");
    assert_eq!(states(&s), count_floating, "no Move step");
    assert!(s.active().unwrap().doc == painted);
    assert!(!object(&s, id).smart_filters.is_empty());
}

#[test]
fn partial_locks_leave_the_smart_filter_menu_working() {
    let (mut s, id) = filtered_smart_object();
    s.edit("lock", |doc, _| {
        let locks = &mut doc.layer_mut(id).unwrap().locks;
        (locks.pixels, locks.position, locks.transparency) = (true, true, true);
        Ok(())
    })
    .unwrap();
    s.execute(DISABLE, json!({})).unwrap();
    s.execute(DELETE_MASK, json!({})).unwrap();
    s.execute(CLEAR, json!({})).unwrap();
    assert!(object(&s, id).smart_filters.is_empty());
}
