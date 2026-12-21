use super::*;

fn bind(s: &mut Session, event: &str, steps: Value) {
    s.execute("file.scripts.scriptEventsManager", json!({"add": {"event": event, "steps": steps}})).unwrap();
}

#[test]
fn start_save_is_listed_between_open_and_save_and_respects_disabled_bindings() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 8})).unwrap();
    bind(&mut s, "startSaveDocument", json!(["file.close"]));
    let list = s.execute("file.scripts.scriptEventsManager", json!({"enabled": false})).unwrap();
    let events = list["events"].as_array().unwrap();
    let open = events.iter().position(|event| event["id"] == "openDocument").unwrap();
    assert_eq!(events[open + 1], json!({"id": "startSaveDocument", "label": "Start Save Document"}));
    assert_eq!(events[open + 2]["id"], "saveDocument");
    assert_eq!(document_save_started(&mut s), Some(0));
    assert!(s.active().is_some());
}

#[test]
fn start_edits_reach_the_file_and_save_edits_stay_in_the_tab() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 8})).unwrap();
    let doc = s.active().unwrap().doc.id;
    bind(&mut s, "startSaveDocument", json!(["image.imageRotation.90cw"]));
    bind(&mut s, "saveDocument", json!(["image.imageRotation.90ccw"]));

    assert_eq!(document_save_started(&mut s), Some(1));
    let (bytes, _) = crate::file_cmds::encode(&s.active().unwrap().doc, "saved.png", None).unwrap();
    let _ = document_saved(&mut s, doc);

    let written = import("saved.png", &bytes).unwrap();
    assert_eq!((written.size.width, written.size.height), (8, 12));
    let active = &s.active().unwrap().doc;
    assert_eq!((active.size.width, active.size.height), (12, 8));
    assert_eq!(s.file_menu.event_log[0]["event"], "startSaveDocument");
    assert_eq!(s.file_menu.event_log[1]["event"], "saveDocument");
}

#[test]
fn failed_start_step_is_logged_and_leaves_the_document_available_to_save() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 8})).unwrap();
    bind(&mut s, "startSaveDocument", json!([["layer.delete", {"layer": u64::MAX}]]));
    assert_eq!(document_save_started(&mut s), Some(1));
    assert!(s.file_menu.event_log[0]["results"][0]["error"].is_string());
}

#[test]
fn closing_the_save_target_does_not_redirect_the_write_to_another_tab() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let other = s.active().unwrap().doc.id;
    s.execute("file.new", json!({"width": 12, "height": 8})).unwrap();
    s.execute("image.imageRotation.90cw", json!({})).unwrap();
    let target = s.active().unwrap().doc.id;
    bind(&mut s, "startSaveDocument", json!(["file.close"]));
    assert_eq!(document_save_started(&mut s), None);
    assert!(s.tracked(other).is_some());
    let restored = s.active().unwrap();
    assert_eq!(restored.doc.id, target);
    assert!(restored.is_dirty());
    assert_eq!(restored.doc.size.width, 8);
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.size.width, 12);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn reopening_the_same_file_does_not_replace_unsaved_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("original.pcraft").to_string_lossy().into_owned();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 8})).unwrap();
    let original = s.active().unwrap().doc.id;
    crate::file_cmds::save_doc(&s.active().unwrap().doc, &path, None).unwrap();
    s.saved_to(path.clone());
    s.execute("image.imageRotation.90cw", json!({})).unwrap();
    bind(&mut s, "startSaveDocument", json!(["file.close", ["file.openAs", {"path": path}]]));

    assert_eq!(document_save_started(&mut s), None);
    let reopened = s.tracked(original).unwrap();
    assert_eq!(reopened.path.as_deref(), Some(path.as_str()));
    assert_eq!(reopened.doc.size.width, 12);
    let recovered = s.active().unwrap();
    assert_ne!(recovered.doc.id, original);
    assert!(recovered.path.is_none());
    assert!(recovered.is_dirty());
    assert_eq!(recovered.doc.size.width, 8);
    assert!(recovered.history.can_undo());
}

#[test]
fn close_all_keeps_the_unsaved_edits_in_both_tabs() {
    let mut s = crate::session();
    for width in [12, 16] {
        s.execute("file.new", json!({"width": width, "height": 8})).unwrap();
        s.execute("image.imageRotation.90cw", json!({})).unwrap();
    }
    bind(&mut s, "startSaveDocument", json!(["file.closeAll"]));
    assert_eq!(document_save_started(&mut s), None);
    assert_eq!(s.documents().len(), 2);
    assert!(s.documents().iter().all(|st| st.is_dirty() && st.doc.size.width == 8));
}

#[test]
fn recovering_another_dirty_tab_keeps_the_unswitched_save_target() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 8})).unwrap();
    s.execute("image.imageRotation.90cw", json!({})).unwrap();
    let other = s.active().unwrap().doc.id;
    s.execute("file.new", json!({"width": 16, "height": 8})).unwrap();
    let target = s.active_tracked().unwrap().source();
    bind(&mut s, "startSaveDocument", json!(["file.closeOthers", "image.imageRotation.90cw"]));

    assert_eq!(document_save_started(&mut s), Some(1));
    assert!(s.active_tracked().unwrap().source() == target);
    assert_eq!(s.active().unwrap().doc.size.height, 16);
    assert!(s.tracked(other).unwrap().is_dirty());
}

#[test]
fn everything_keeps_running_only_after_the_write() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 8})).unwrap();
    let doc = s.active().unwrap().doc.id;
    bind(&mut s, "everything", json!(["file.close"]));
    assert_eq!(document_save_started(&mut s), Some(0));
    assert!(s.active().is_some());
    let _ = document_saved(&mut s, doc);
    assert!(s.active().is_none());
}

#[test]
fn only_a_top_level_start_save_gets_a_fresh_step_budget() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 8})).unwrap();
    bind(&mut s, "startSaveDocument", json!(["image.imageRotation.90cw"]));
    s.recording.script_steps = MAX_SCRIPT_STEPS;
    assert_eq!(document_save_started(&mut s), Some(1));
    assert_eq!(s.active().unwrap().doc.size.width, 8);
    s.recording.script_depth = 1;
    s.recording.script_steps = MAX_SCRIPT_STEPS;
    assert_eq!(document_save_started(&mut s), Some(1));
    assert_eq!(s.active().unwrap().doc.size.width, 8);
    assert!(s.file_menu.event_log[1]["results"][0]["error"].is_string());
}

#[test]
fn browse_shares_the_start_save_budget_across_bindings() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 8})).unwrap();
    bind(&mut s, "startSaveDocument", json!(["image.imageRotation.90cw"]));
    bind(&mut s, "startSaveDocument", json!([["file.scripts.browse", {"steps": ["image.imageRotation.90ccw"]}]]));
    assert_eq!(document_save_started(&mut s), Some(2));
    assert_eq!(s.recording.script_steps, 3, "first binding, Browse and its step");
    assert_eq!(s.recording.script_depth, 0);
    assert_eq!(s.active().unwrap().doc.size.width, 12);

    // With two steps left the Browse command fits, but its rotation does not.
    s.recording.script_depth = 1;
    s.recording.script_steps = MAX_SCRIPT_STEPS - 2;
    assert_eq!(document_save_started(&mut s), Some(2));
    assert_eq!(s.active().unwrap().doc.size.width, 8);
    assert_eq!(s.recording.script_depth, 1);
}

#[test]
fn switching_away_and_back_invalidates_the_pending_save() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 8})).unwrap();
    let original = s.active().unwrap().doc.id;
    bind(&mut s, "startSaveDocument", json!([["file.new", {"width": 8, "height": 8}], "file.close"]));
    assert_eq!(document_save_started(&mut s), None);
    assert_eq!(s.active().unwrap().doc.id, original);
}
