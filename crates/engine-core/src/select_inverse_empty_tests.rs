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
    session.execute("select.inverse", json!({})).unwrap();

    let selection = session.active().unwrap().doc.selection.as_ref().expect("the soft inverse is a selection");
    let mut value = [0.0];
    selection.read_pixel(0, 0, &mut value);
    assert_eq!(value[0], 1.0, "far from the feathered square the inverse is fully selected");
    assert!(session.is_enabled("select.deselect"));
}

/// #31843: the reply tells a script that nothing is selected; an inverse that leaves something keeps the `null` reply.
#[test]
fn the_reply_says_when_the_inverse_leaves_nothing() {
    let mut session = session_4x3();
    session.execute("select.all", json!({})).unwrap();
    assert_eq!(session.execute("select.inverse", json!({})).unwrap(), json!({"noPixels": true}));

    session.execute("select.rect", json!({"x": 0, "y": 0, "width": 2, "height": 3})).unwrap();
    assert_eq!(session.execute("select.inverse", json!({})).unwrap(), json!(null));
}
