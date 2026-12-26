//! Trim distinguishes no detected content from content reaching every edge (#26690).

use std::sync::Arc;

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

fn document(background: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6, "background": background})).unwrap();
    s
}

fn assert_trim_noop(s: &mut Session, params: Value) {
    let before = s.active().unwrap();
    let doc = before.doc.clone();
    let revision = before.revision;
    let steps = before.history.past_len();
    let result = s.execute("image.trim", params.clone()).unwrap();
    let after = s.active().unwrap();
    assert_eq!(result, json!({"x": 0, "y": 0, "width": doc.size.width, "height": doc.size.height}), "{params}");
    assert!(Arc::ptr_eq(&doc, &after.doc), "document changed for {params}");
    assert_eq!(after.revision, revision, "{params}");
    assert_eq!(after.history.past_len(), steps, "{params}");
}

#[test]
fn trim_without_detected_content_is_a_noop() {
    for corner in ["topLeft", "bottomRight"] {
        assert_trim_noop(&mut document("white"), json!({"basedOn": corner}));
    }
    assert_trim_noop(&mut document("transparent"), json!({"basedOn": "transparent"}));
}

#[test]
fn trim_with_all_sides_disabled_leaves_trimmable_pixels_alone() {
    let mut s = document("transparent");
    s.edit("paint", |doc, _| {
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(2, 1, 5, 4), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    assert_trim_noop(&mut s, json!({"left": false, "top": false, "right": false, "bottom": false}));

    // Leaving just the left side enabled still removes that margin.
    let result = s.execute("image.trim", json!({"top": false, "right": false, "bottom": false})).unwrap();
    assert_eq!(result, json!({"x": 2, "y": 0, "width": 6, "height": 6}));
    assert_eq!(s.active().unwrap().doc.size.width, 6);
}

#[test]
fn trim_with_content_spanning_the_canvas_still_records_one_edit() {
    // An opaque layer, not a Background: a visible Background refuses Transparent pixels (#26687).
    let mut s = document("transparent");
    super::trim_background_tests::paint(&mut s, Rect::new(0, 0, 8, 6), [1.0, 1.0, 1.0, 1.0]);
    let steps = s.active().unwrap().history.past_len();
    let result = s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap();
    assert_eq!(result, json!({"x": 0, "y": 0, "width": 8, "height": 6}));
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), steps + 1);
    assert_eq!(history.undo_label(), Some("Trim"));
}
