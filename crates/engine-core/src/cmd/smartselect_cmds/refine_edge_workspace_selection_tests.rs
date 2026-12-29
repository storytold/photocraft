//! #18178 review: Select and Mask opened with no selection or layer mask commits the selection its workspace tools
//! drew, while the parameterless call and the Select menu keep refusing.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::Size;

use super::*;

fn session_without_selection() -> Session {
    let doc = Document::with_background("t", Size::new(64, 64), ColorMode::Rgb, SampleType::U8, Color::rgb(0.1, 0.1, 0.1));
    let mut s = crate::session();
    s.add_document(doc, None);
    s
}

fn lasso() -> Value {
    json!({"tool": "lasso", "points": [[10, 10], [50, 10], [50, 50], [10, 50]]})
}

#[test]
fn a_lasso_drawn_in_the_workspace_is_committed_when_nothing_was_selected() {
    let mut s = session_without_selection();
    assert!(s.active().unwrap().doc.selection.is_none());
    s.execute("select.refineEdge", json!({"edits": [lasso()]})).expect("the workspace's edits are admitted");
    assert!(s.active().unwrap().doc.selection.is_some(), "the lasso became the selection");
}

#[test]
fn the_menu_entry_and_a_call_with_no_drawing_edit_still_refuse_with_no_selection() {
    let mut s = session_without_selection();
    assert!(!s.is_enabled("select.refineEdge"), "the Select menu entry stays greyed");
    assert!(s.execute("select.refineEdge", json!({})).is_err());
    assert!(s.execute("select.refineEdge", json!({"edits": [{"tool": "clear"}]})).is_err());
    assert!(s.active().unwrap().doc.selection.is_none());
}

#[test]
fn invert_in_the_workspace_is_committed_when_nothing_was_selected() {
    let mut s = session_without_selection();
    s.execute("select.refineEdge", json!({"edits": [{"tool": "invert"}]})).expect("inverting nothing selects the canvas");
    assert!(s.active().unwrap().doc.selection.is_some(), "the canvas became the selection");
}
