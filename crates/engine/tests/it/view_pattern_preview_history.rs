//! #32398: Turning View › Pattern Preview on or off adds one history state named "Pattern Preview",
//! and Undo / Redo / History jumps switch Pattern Preview with it.

use photocraft_engine::Session;
use serde_json::json;

fn session_with_doc() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    s
}

#[test]
fn turning_pattern_preview_on_and_off_each_add_one_named_history_state() {
    let mut s = session_with_doc();
    let initial = s.active().unwrap().history.past_len();
    assert!(!s.active().unwrap().pattern_preview());

    assert_eq!(s.execute("view.patternPreview", json!({})).unwrap(), json!(true));
    let st = s.active().unwrap();
    assert!(st.pattern_preview());
    assert_eq!(st.history.past_len(), initial + 1);
    assert_eq!(st.history.undo_label(), Some("Pattern Preview"));

    // Setting it to the state it already has is a no-op and adds no history state.
    assert_eq!(s.execute("view.patternPreview", json!({"on": true})).unwrap(), json!(true));
    assert_eq!(s.active().unwrap().history.past_len(), initial + 1);

    assert_eq!(s.execute("view.patternPreview", json!({})).unwrap(), json!(false));
    let st = s.active().unwrap();
    assert!(!st.pattern_preview());
    assert_eq!(st.history.past_len(), initial + 2);
    assert_eq!(st.history.undo_label(), Some("Pattern Preview"));

    assert_eq!(s.execute("view.patternPreview", json!({"on": false})).unwrap(), json!(false));
    assert_eq!(s.active().unwrap().history.past_len(), initial + 2);
}

#[test]
fn undo_redo_and_history_select_restore_pattern_preview() {
    let mut s = session_with_doc();
    let initial = s.active().unwrap().history.past_len();

    s.execute("view.patternPreview", json!({})).unwrap();
    assert!(s.active().unwrap().pattern_preview());

    // An intervening edit keeps Pattern Preview on in its state.
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(s.active().unwrap().pattern_preview());

    s.execute("view.patternPreview", json!({})).unwrap();
    assert!(!s.active().unwrap().pattern_preview());

    // Undo turning Pattern Preview off -> back on.
    assert!(s.undo());
    assert!(s.active().unwrap().pattern_preview());

    // Undo the new layer -> still on.
    assert!(s.undo());
    assert!(s.active().unwrap().pattern_preview());

    // Undo turning Pattern Preview on -> back off.
    assert!(s.undo());
    assert!(!s.active().unwrap().pattern_preview());

    // Redo turning Pattern Preview on -> back on.
    assert!(s.redo());
    assert!(s.active().unwrap().pattern_preview());

    // Redo new layer -> still on.
    assert!(s.redo());
    assert!(s.active().unwrap().pattern_preview());

    // Redo turning Pattern Preview off -> back off.
    assert!(s.redo());
    assert!(!s.active().unwrap().pattern_preview());

    // Jumping directly in History restores the target state's Pattern Preview.
    s.execute("history.selectState", json!({"state": initial + 1})).unwrap();
    assert!(s.active().unwrap().pattern_preview());

    s.execute("history.selectState", json!({"state": initial})).unwrap();
    assert!(!s.active().unwrap().pattern_preview());

    s.execute("history.selectState", json!({"state": initial + 3})).unwrap();
    assert!(!s.active().unwrap().pattern_preview());
}

#[test]
fn non_linear_history_and_delete_state_preserve_pattern_preview() {
    let mut s = session_with_doc();
    s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();

    s.execute("view.patternPreview", json!({})).unwrap();
    assert!(s.active().unwrap().pattern_preview());

    // Step back to off, then record a new edit: non-linear history keeps the earlier Pattern Preview state.
    assert!(s.undo());
    assert!(!s.active().unwrap().pattern_preview());
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(!s.active().unwrap().pattern_preview());

    // Stepping back onto the kept Pattern Preview state turns it on; redoing back to New Layer turns it off.
    assert!(s.undo());
    assert!(s.active().unwrap().pattern_preview());
    assert!(s.redo());
    assert!(!s.active().unwrap().pattern_preview());

    // Deleting the current Pattern Preview state restores the state before it.
    s.execute("view.patternPreview", json!({})).unwrap();
    assert!(s.active().unwrap().pattern_preview());
    let current = s.active().unwrap().history.past_len();
    s.execute("history.deleteState", json!({"state": current})).unwrap();
    assert!(!s.active().unwrap().pattern_preview());
}

#[test]
fn closing_a_document_keeps_the_pattern_preview_of_the_one_left_active() {
    let mut s = session_with_doc();
    s.execute("view.patternPreview", json!({})).unwrap();
    // B inherits on, then turns it off.
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    assert!(s.active().unwrap().pattern_preview());
    s.execute("view.patternPreview", json!({})).unwrap();
    assert!(!s.active().unwrap().pattern_preview());

    // Closing B makes A active; a headless session keeps A's value.
    assert!(s.close(1).is_some());
    assert!(s.active().unwrap().pattern_preview());
    assert!(s.close(0).is_some());
    assert!(s.active().is_none());

    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    assert!(s.active().unwrap().pattern_preview());
}

#[test]
fn artboards_refuse_turning_on_without_history_state() {
    let mut s = session_with_doc();
    s.execute("layer.new.artboard", json!({"rect": [0, 0, 20, 20]})).unwrap();
    let before = s.active().unwrap().history.past_len();
    assert!(!s.is_enabled("view.patternPreview"));
    let err = s.execute("view.patternPreview", json!({})).unwrap_err();
    assert!(err.to_string().contains("artboards"), "{err}");
    assert_eq!(s.active().unwrap().history.past_len(), before);
    assert!(!s.active().unwrap().pattern_preview());
}
