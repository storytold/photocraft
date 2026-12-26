//! A document without a note needs a hint about adding one (#31277).

use super::notes_panel_empty_note_tests::{panel, shows_hint};
use serde_json::json;

#[test]
fn the_note_tool_hint_returns_after_deleting_the_last_note() {
    let mut h = panel();
    let hint = "Use the Note tool to add a note";
    assert!(shows_hint(&h, hint));
    for deletion in [json!({"index": 0}), json!({"all": true})] {
        h.state_mut().run("notes.add", json!({"x": 10, "y": 10, "text": "Check"})).unwrap();
        h.state_mut().ui.analysis.note_selected = None;
        h.run_steps(4);
        assert!(shows_hint(&h, "Click a note to view or edit"));
        h.state_mut().run("notes.delete", deletion).unwrap();
        h.run_steps(4);
        assert!(shows_hint(&h, hint));
    }
}
