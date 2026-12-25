//! Erase to History may convert bit depth, but its source must match the document colour mode.

use serde_json::json;

#[test]
fn erasing_from_before_or_after_a_mode_conversion() {
    for change in ["image.mode.cmyk", "image.mode.indexedColor"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 24, "background": "#0000ff"})).unwrap();
        let snap = s.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].clone();
        s.execute(change, json!({})).unwrap();
        let converted = s.active().unwrap().history.past_len();
        let source_pixel = s.active().unwrap().doc.layers[0].surface().unwrap().pixel(12, 12);
        s.execute("edit.fill", json!({"color": "#ffffff"})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        let mut p = json!({"eraseToHistory": true, "points": [[12,12]], "size": 9, "hardness": 100, "snapshot": snap});
        let error = s.execute("paint.historyBrush", p.clone()).expect_err(change);
        assert!(error.to_string().contains("current color mode"), "{error}");
        assert!(s.active().unwrap().doc == before);
        assert_eq!(s.active().unwrap().history.past_len(), steps);

        p.as_object_mut().unwrap().remove("snapshot");
        p["state"] = json!(converted);
        s.execute("paint.historyBrush", p).unwrap();
        let st = s.active().unwrap();
        assert_ne!(before.layers[0].surface().unwrap().pixel(12, 12), source_pixel);
        assert_eq!(st.doc.layers[0].surface().unwrap().pixel(12, 12), source_pixel);
        assert_eq!(st.history.past_len(), steps + 1);
        assert_eq!(st.history.entries().last().map(String::as_str), Some("History Eraser"));
        assert!(s.undo());
        assert!(s.active().unwrap().doc == before);
    }
}

// #28514: Erase to History tells a filter mask that was deleted from one never painted by the source itself, whatever
// became of the states around it.
use crate::history_source::{MissingMask, eraser_source_lacks_mask};
use photocraft_doc::LayerId;

/// A smart object with a smart filter and no filter mask yet.
fn smart_session() -> (crate::Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    (s, id)
}

fn paint_mask(s: &mut crate::Session) {
    s.execute("edit.fill", json!({"contents": "color", "color": "#ffffff", "target": "filterMask"})).unwrap();
}

fn delete_mask(s: &mut crate::Session) {
    s.execute("layer.smartFilter.deleteFilterMask", json!({})).unwrap();
}

fn lacks(s: &crate::Session, id: LayerId) -> Option<MissingMask> {
    eraser_source_lacks_mask(s.active().unwrap(), id, true)
}

fn set_source_to_current(s: &mut crate::Session) {
    let row = s.active().unwrap().history.past_len();
    s.execute("history.setSource", json!({"state": row})).unwrap();
}

#[test]
fn a_mask_painted_on_another_branch_is_not_a_deleted_mask() {
    // Non-linear: the source is made after the painted state was undone, and is listed after it.
    let (mut s, id) = smart_session();
    paint_mask(&mut s);
    assert!(s.undo());
    s.active_mut().unwrap().history.non_linear = true;
    s.execute("layer.setProps", json!({"opacity": 0.5})).unwrap();
    set_source_to_current(&mut s);
    assert_eq!(lacks(&s, id), None);
    // Linear: the source is undone and kept below the newly painted state.
    let (mut s, id) = smart_session();
    s.execute("layer.setProps", json!({"opacity": 0.5})).unwrap();
    set_source_to_current(&mut s);
    assert!(s.undo());
    paint_mask(&mut s);
    assert_eq!(lacks(&s, id), None);
}

#[test]
fn a_deleted_mask_stays_deleted_when_the_painted_state_is_gone() {
    // The deletion is the source, undone past the painted state and kept below another edit.
    let (mut s, id) = smart_session();
    paint_mask(&mut s);
    delete_mask(&mut s);
    set_source_to_current(&mut s);
    assert!(s.undo() && s.undo());
    s.execute("layer.setProps", json!({"opacity": 0.5})).unwrap();
    assert_eq!(lacks(&s, id), Some(MissingMask::Mask));
    // The states before the source, and the one a snapshot was taken at, fall off the history.
    for snapshot in [false, true] {
        let (mut s, id) = smart_session();
        paint_mask(&mut s);
        delete_mask(&mut s);
        if snapshot {
            let taken = s.execute("history.newSnapshot", json!({"from": "currentLayer"})).unwrap()["snapshot"].clone();
            s.execute("history.setSource", json!({"snapshot": taken})).unwrap();
        } else {
            set_source_to_current(&mut s);
        }
        s.active_mut().unwrap().history.max_states = 2;
        for _ in 0..4 {
            paint_mask(&mut s);
            delete_mask(&mut s);
        }
        paint_mask(&mut s);
        assert_eq!(lacks(&s, id), Some(MissingMask::Mask), "snapshot={snapshot}");
    }
}

#[test]
fn a_filter_added_after_the_stack_was_cleared_starts_with_a_never_painted_mask() {
    let (mut s, id) = smart_session();
    paint_mask(&mut s);
    delete_mask(&mut s);
    s.execute("layer.smartFilter.clearSmartFilters", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    set_source_to_current(&mut s);
    assert_eq!(lacks(&s, id), None);
}

#[test]
fn a_source_whose_smart_object_has_no_smart_filters_keeps_the_commands_refusal() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    set_source_to_current(&mut s);
    s.execute("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    assert_eq!(lacks(&s, id), None);
}
