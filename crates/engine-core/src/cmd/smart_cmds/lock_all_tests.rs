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
