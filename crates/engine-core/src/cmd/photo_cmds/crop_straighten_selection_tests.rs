//! Crop and Straighten Photos uses up the scan's selection: after a run that finds a photo the source has none, as one
//! history step (#29955).

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::Document;
use photocraft_geom::{Rect, Size};
use serde_json::{Value, json};

use crate::Session;

const CROP: &str = "file.automate.cropAndStraightenPhotos";

/// A light scan with a red photo on the left and two blue ones on the right.
fn scan() -> Session {
    let mut doc = Document::with_background("scan", Size::new(480, 340), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let surf = doc.layers[0].surface_mut().unwrap();
    for (area, [r, g, b]) in
        [(Rect::new(30, 60, 190, 170), [0.6, 0.1, 0.1]), (Rect::new(290, 30, 440, 140), [0.1, 0.2, 0.6]), (Rect::new(290, 190, 440, 310), [0.1, 0.2, 0.6])]
    {
        surf.fill_rect(area, &[r, g, b, 1.0][..surf.format().channels()]);
    }
    let mut s = crate::session();
    s.add_document(doc, None);
    s
}

fn select(s: &mut Session, x: i32, y: i32, width: i32, height: i32) {
    s.execute("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
}

fn photos(reply: &Value) -> usize {
    reply["photos"].as_array().unwrap().len()
}

#[test]
fn a_run_drops_the_selection_in_one_undoable_step() {
    let mut s = scan();
    // Both blue photos, so the second copy is made while the first is the active document.
    select(&mut s, 270, 10, 200, 320);
    let before = s.documents()[0].doc.clone();
    let steps = s.documents()[0].history.past_len();

    let reply = s.execute(CROP, json!({})).unwrap();
    assert_eq!(photos(&reply), 2, "only the selected photos: {reply}");
    assert_eq!(s.documents().len(), 3);

    let source = &s.documents()[0];
    assert!(source.doc.selection.is_none());
    assert_eq!(source.history.past_len(), steps + 1);
    assert_eq!(*source.doc, Document { selection: None, ..(*before).clone() }, "nothing else changed");
    for copy in &s.documents()[1..] {
        assert!(copy.doc.selection.is_none());
        assert_eq!(copy.history.entries(), vec!["Duplicate Image", "Crop"], "the step belongs to the scan, not to {}", copy.doc.name);
    }

    s.set_active(0);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.documents()[0].doc, before, "one Undo brings the selection back");
    s.execute("edit.redo", json!({})).unwrap();
    assert!(s.documents()[0].doc.selection.is_none());
}

#[test]
fn a_run_without_a_selection_adds_no_step() {
    let mut s = scan();
    let before = s.documents()[0].doc.clone();
    let steps = s.documents()[0].history.past_len();
    assert_eq!(photos(&s.execute(CROP, json!({})).unwrap()), 3);
    assert_eq!(s.documents()[0].doc, before);
    assert_eq!(s.documents()[0].history.past_len(), steps);
}

#[test]
fn the_selection_stays_when_no_photo_is_found_or_the_command_is_refused() {
    for refused in [false, true] {
        let mut s = scan();
        if refused {
            select(&mut s, 270, 10, 200, 320);
            let st = s.active_mut().unwrap();
            let id = st.active_layer.unwrap();
            std::sync::Arc::make_mut(st.doc_mut()).layer_mut(id).unwrap().visible = false;
        } else {
            // Plain background only.
            select(&mut s, 200, 10, 80, 320);
        }
        let before = s.documents()[0].doc.clone();
        let steps = s.documents()[0].history.past_len();
        s.execute(CROP, json!({})).unwrap_err();
        assert_eq!(s.documents().len(), 1);
        assert!(before.selection.is_some());
        assert_eq!(s.documents()[0].doc, before);
        assert_eq!(s.documents()[0].history.past_len(), steps);
    }
}
