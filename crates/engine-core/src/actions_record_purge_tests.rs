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

/// Only the action leaves a purge out: the History Log and the Layers panel's typed fields read it
/// from the journal.
#[test]
fn a_purge_while_recording_stays_in_the_journal() {
    let mut s = recording();
    s.execute("edit.purge.videoCache", json!({})).unwrap();
    assert_eq!(s.journal.last().map(|(id, _)| id.as_str()), Some("edit.purge.videoCache"));
    assert_eq!(recorded_steps(&mut s), ["layer.new.layer", "layer.new.layer"]);
}
