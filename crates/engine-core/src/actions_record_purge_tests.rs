//! Edit › Purge used while an action is recorded (#29705).

use serde_json::json;

use crate::Session;

/// A session recording an action, with one New Layer in it and pixels on the clipboard.
fn recording() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("actions.record", json!({"name": "Purge"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

/// The command ids of the action, once a last New Layer is recorded.
fn recorded_steps(s: &mut Session) -> Vec<String> {
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let action = s.execute("actions.get", json!({"action": "Purge"})).unwrap();
    action["steps"].as_array().unwrap().iter().map(|step| step[0].as_str().unwrap().to_string()).collect()
}

#[test]
fn purging_histories_and_the_video_cache_adds_no_step() {
    let mut s = recording();
    s.execute("edit.purge.histories", json!({})).unwrap();
    s.execute("edit.purge.videoCache", json!({})).unwrap();
    assert_eq!(recorded_steps(&mut s), ["layer.new.layer", "layer.new.layer"]);
}

#[test]
fn every_purge_runs_while_recording_and_adds_no_step() {
    let _purge_test_guard = crate::edit_menu_cmds::PURGE_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for (id, takes_undo, takes_clipboard) in [
        ("edit.purge.undo", true, false),
        ("edit.purge.clipboard", false, true),
        ("edit.purge.histories", true, false),
        ("edit.purge.videoCache", false, false),
        ("edit.purge.all", true, true),
    ] {
        let mut s = recording();
        let past = s.active().unwrap().history.past_len();
        s.execute(id, json!({})).unwrap();
        assert_eq!(s.active().unwrap().history.past_len() < past, takes_undo, "{id}: undo states");
        assert_eq!(s.clipboard.is_none(), takes_clipboard, "{id}: clipboard");
        assert_eq!(recorded_steps(&mut s), ["layer.new.layer", "layer.new.layer"], "{id}");
    }
}

/// A purge leaves no journal entry to end a run of edits with one coalesce key, so it ends the
/// run itself: Undo after the next edit goes back to the value before it.
#[test]
fn a_purge_ends_the_run_of_edits_with_one_coalesce_key() {
    let _purge_test_guard = crate::edit_menu_cmds::PURGE_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for id in ["edit.purge.undo", "edit.purge.clipboard", "edit.purge.histories", "edit.purge.videoCache", "edit.purge.all"] {
        let mut s = recording();
        let opacity = |s: &Session| {
            let st = s.active().unwrap();
            st.doc.layer(st.active_layer.unwrap()).unwrap().opacity
        };
        s.execute("layer.setProps", json!({"opacity": 0.5, "coalesce": "field"})).unwrap();
        let first = opacity(&s);
        s.execute(id, json!({})).unwrap();
        s.execute("layer.setProps", json!({"opacity": 0.25, "coalesce": "field"})).unwrap();
        assert!(opacity(&s) < first, "{id}: the second value applies");
        assert!(s.undo(), "{id}");
        assert_eq!(opacity(&s), first, "{id}: one Undo returns to the first value");
    }
}

/// Purge › Clipboard and Video Cache leave an open type edit's state alone: it can still be
/// stepped back, and typing goes on in the same state.
#[test]
fn a_purge_that_keeps_the_history_keeps_an_open_type_edit() {
    for id in ["edit.purge.clipboard", "edit.purge.videoCache"] {
        let mut s = recording();
        s.execute("type.create", json!({"x": 1, "y": 5, "text": "a", "size": 4, "coalesce": "type-1"})).unwrap();
        s.execute("type.edit", json!({"text": "ab", "coalesce": "type-1"})).unwrap();
        let past = s.active().unwrap().history.past_len();
        s.execute(id, json!({})).unwrap();
        s.execute("type.edit", json!({"text": "abc", "coalesce": "type-1"})).unwrap();
        assert_eq!(s.active().unwrap().history.past_len(), past, "{id}: still one state");
        let step = s.execute("type.editStep", json!({"session": "type-1"})).unwrap();
        assert_eq!(step["stepped"], true, "{id}");
    }
}
