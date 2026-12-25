//! #27622: closing the document a clone source was set in empties its Clone Source slot, as in the
//! reference application: the slot is a new, unused one, and the selected slot and the overlay
//! settings stay. A copy of the closed document opened later is not the source (#13124).

use serde_json::json;

use crate::Session;
use crate::presets::PresetsExt;
use crate::presets::clone_source::{CloneSource, mapping};

/// The documents "Source" and "Other", with "Other" active.
fn session() -> Session {
    let mut s = crate::session();
    for name in ["Source", "Other"] {
        s.execute("file.new", json!({"name": name, "width": 32, "height": 32})).unwrap();
    }
    s
}

/// Sets slot `index` in document `document`, with every value of the slot away from its default.
fn set_slot(s: &mut Session, index: usize, document: usize) {
    s.execute(
        "cloneSource.set",
        json!({"index": index, "source": [10, 12], "offset": [4, 6], "document": document, "width": 50, "height": 80, "linked": true, "rotation": 30, "flipH": true, "flipV": true}),
    )
    .unwrap();
}

fn slot(s: &Session, index: usize) -> CloneSource {
    s.presets().clone.slots[index].clone()
}

/// What a stroke from the active slot answers when it may not paint.
fn refusal(s: &mut Session) -> String {
    mapping(s, &json!({}), (20.0, 20.0), "paint.cloneStamp").unwrap_err().to_string()
}

#[test]
fn closing_the_source_document_empties_its_slot() {
    let mut s = session();
    set_slot(&mut s, 0, 0);
    assert!(slot(&s, 0).offset().is_some() && slot(&s, 0).scale == [50.0, 80.0], "the fixture: the slot is set");
    s.execute("file.close", json!({"document": 0})).unwrap();
    assert_eq!(slot(&s, 0), CloneSource::default());
}

#[test]
fn every_slot_with_its_source_in_the_closed_document_is_emptied() {
    let mut s = session();
    for index in [0, 2, 4] {
        set_slot(&mut s, index, 0);
    }
    s.execute("file.close", json!({"document": 0})).unwrap();
    for index in [0, 2, 4] {
        assert_eq!(slot(&s, index), CloneSource::default(), "slot {index}");
    }
}

#[test]
fn a_slot_with_its_source_in_another_open_document_is_unchanged() {
    let mut s = session();
    set_slot(&mut s, 0, 0);
    set_slot(&mut s, 1, 1);
    let kept = slot(&s, 1);
    s.execute("file.close", json!({"document": 0})).unwrap();
    assert_eq!(slot(&s, 1), kept);
    let listed = s.execute("cloneSource.list", json!({})).unwrap()["sources"][1].clone();
    assert_eq!(listed["document"], json!(0), "the source document is the first tab now");
}

#[test]
fn a_slot_that_never_had_a_source_keeps_its_values() {
    let mut s = session();
    s.execute("cloneSource.set", json!({"index": 1, "width": 50, "rotation": 30, "flipH": true})).unwrap();
    let kept = slot(&s, 1);
    assert_ne!(kept, CloneSource::default(), "the fixture: the slot has values of its own");
    s.execute("file.close", json!({"document": 0})).unwrap();
    s.execute("file.close", json!({"document": 0})).unwrap();
    assert_eq!(slot(&s, 1), kept);
}

#[test]
fn the_selected_slot_and_the_overlay_stay_after_every_document_is_closed() {
    let mut s = session();
    for index in 0..5 {
        set_slot(&mut s, index, index % 2);
    }
    s.execute("cloneSource.select", json!({"index": 3})).unwrap();
    s.execute("cloneSource.overlay", json!({"opacity": 34, "invert": true})).unwrap();
    let overlay = s.presets().clone.overlay.clone();
    s.execute("file.close", json!({"document": 0})).unwrap();
    s.execute("file.close", json!({"document": 0})).unwrap();
    assert!(s.documents().is_empty());
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    for index in 0..5 {
        assert_eq!(slot(&s, index), CloneSource::default(), "slot {index}");
    }
    assert_eq!((s.presets().clone.active, &s.presets().clone.overlay), (3, &overlay));
}

#[test]
fn an_emptied_slot_refuses_a_stroke_like_a_slot_that_never_had_a_source() {
    let mut s = session();
    set_slot(&mut s, 0, 0);
    s.execute("file.close", json!({"document": 0})).unwrap();
    let emptied = refusal(&mut s);
    s.execute("cloneSource.select", json!({"index": 1})).unwrap();
    assert_eq!(emptied, refusal(&mut s));
}

#[test]
fn a_copy_of_the_closed_document_does_not_bring_the_source_back() {
    let mut s = session();
    set_slot(&mut s, 0, 0);
    let copy = (*s.close(0).unwrap().doc).clone();
    let opened = s.add_document(copy, None);
    assert_eq!(slot(&s, 0), CloneSource::default());
    // Neither in the other document nor in the copy itself.
    for painted in [0, opened] {
        assert!(s.set_active(painted));
        assert!(refusal(&mut s).contains("missing `source`"), "document {painted}");
    }
}
