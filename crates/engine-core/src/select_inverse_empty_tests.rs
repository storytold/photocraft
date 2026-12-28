//! #31842: Select Inverse of a selection that covers the whole canvas leaves no selection.

use crate::Session;
use serde_json::json;

fn session_4x3() -> Session {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 4, "height": 3})).unwrap();
    session
}

fn selection_bounds(session: &mut Session) -> serde_json::Value {
    session.execute("document.inspect", json!({})).unwrap()["selectionBounds"].clone()
}

/// The selection's 8-bit coverage over the canvas.
fn coverage(session: &Session) -> Vec<u8> {
    let doc = &session.active().unwrap().doc;
    doc.selection.as_ref().expect("there is a selection").to_interleaved(doc.bounds())
}

#[test]
fn inverse_of_select_all_leaves_no_selection() {
    let mut session = session_4x3();
    session.execute("select.all", json!({})).unwrap();
    let steps = session.active().unwrap().history.past_len();

    session.execute("select.inverse", json!({})).unwrap();

    let active = session.active().unwrap();
    assert!(active.doc.selection.is_none(), "no empty selection is stored");
    assert_eq!(active.history.past_len(), steps + 1);
    assert_eq!(active.history.undo_label(), Some("Select Inverse"));
    assert!(!session.is_enabled("select.deselect"));
    assert!(!session.is_enabled("select.inverse"));
    assert!(session.is_enabled("select.reselect"));
}

#[test]
fn undo_of_the_empty_inverse_restores_the_full_selection() {
    let mut session = session_4x3();
    session.execute("select.all", json!({})).unwrap();
    session.execute("select.inverse", json!({})).unwrap();

    session.execute("edit.undo", json!({})).unwrap();
    assert_eq!(selection_bounds(&mut session), json!([0, 0, 4, 3]));
    assert!(session.is_enabled("select.deselect"));
    assert!(!session.is_enabled("select.reselect"));

    session.execute("edit.redo", json!({})).unwrap();
    assert!(session.active().unwrap().doc.selection.is_none());
}

#[test]
fn reselect_after_the_empty_inverse_restores_the_full_selection() {
    let mut session = session_4x3();
    session.execute("select.all", json!({})).unwrap();
    session.execute("select.inverse", json!({})).unwrap();

    session.execute("select.reselect", json!({})).unwrap();
    assert_eq!(selection_bounds(&mut session), json!([0, 0, 4, 3]));
    assert!(!session.is_enabled("select.reselect"));
}

#[test]
fn inverse_that_leaves_pixels_selected_is_unchanged() {
    let mut session = session_4x3();
    session.execute("select.rect", json!({"x": 1, "y": 1, "width": 2, "height": 1})).unwrap();
    session.execute("select.inverse", json!({})).unwrap();
    assert_eq!(selection_bounds(&mut session), json!([0, 0, 4, 3]));
    session.execute("select.inverse", json!({})).unwrap();
    assert_eq!(selection_bounds(&mut session), json!([1, 1, 2, 1]));
    assert!(session.is_enabled("select.deselect"));
}

#[test]
fn inverse_of_a_soft_selection_stays_a_selection() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
    session.execute("select.rect", json!({"x": 8, "y": 8, "width": 4, "height": 4})).unwrap();
    session.execute("select.modify.feather", json!({"radius": 2})).unwrap();
    let feathered = coverage(&session);
    assert!(feathered.iter().any(|v| (1..255).contains(v)), "the feathered edge is soft");
    session.execute("select.inverse", json!({})).unwrap();
    assert_eq!(coverage(&session), feathered.iter().map(|v| 255 - v).collect::<Vec<_>>());
    assert!(session.is_enabled("select.deselect"));

    // A canvas selected one level short of fully leaves the faintest inverse, which is kept.
    session
        .edit("Soft selection", |doc, _| {
            let mut mask = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
            mask.fill_rect(doc.bounds(), &[254.0 / 255.0]);
            doc.selection = Some(mask);
            Ok(())
        })
        .unwrap();
    session.execute("select.inverse", json!({})).unwrap();
    assert!(coverage(&session).iter().all(|v| *v == 1));
}
