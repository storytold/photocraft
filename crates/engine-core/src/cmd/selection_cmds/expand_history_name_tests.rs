//! History step name of Select › Modify › Expand, measured against the reference application
//! (#27005): the step is "Expand", and it is recorded even when Expand changes nothing.

use super::*;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    s
}

#[test]
fn expand_adds_one_step_named_expand_even_when_nothing_changes() {
    let mut s = session();
    let before = s.active().unwrap().history.past_len();
    let mask_before = current_mask(&s.active().unwrap().doc).1;
    // The selection already covers the canvas, so there is nothing left to grow into.
    s.execute("select.modify.expand", json!({"radius": 3, "applyAtCanvasBounds": false})).unwrap();
    assert!(current_mask(&s.active().unwrap().doc).1 == mask_before, "the full-canvas selection changed");
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), before + 1);
    assert_eq!(history.entries().last().map(|e| e.to_string()).as_deref(), Some("Expand"));
}
