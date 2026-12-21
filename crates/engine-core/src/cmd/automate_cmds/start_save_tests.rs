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
    bind(&mut s, "startSaveDocument", json!(["file.close"]));
    assert_eq!(document_save_started(&mut s), None);
    assert_eq!(s.active().unwrap().doc.id, other);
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
