//! #30371: a document made from a History state (History panel › New Document, `history.newDocument`, or the
//! panel's picker through `copy_row`) starts with one state named "Duplicate State"; its snapshot keeps the
//! document's name. With History Options › Automatically Create First Snapshot off the state stays "Open".
//! File › New keeps "New" and Image › Duplicate keeps "Duplicate Image".
use serde_json::json;

use crate::Session;

fn entries(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries()
}

fn snapshot_names(s: &Session) -> Vec<String> {
    s.active().unwrap().snapshots().iter().map(|snap| snap.name.clone()).collect()
}

/// A document whose current state is "New Layer".
fn document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    assert_eq!(entries(&s).last().map(String::as_str), Some("New Layer"));
    s
}

#[test]
fn the_current_state_copy_starts_with_duplicate_state() {
    let mut s = document();
    let r = s.execute("history.newDocument", json!({})).unwrap();
    assert_eq!(r["name"], json!("New Layer"), "named after the state");
    assert_eq!(entries(&s), vec!["Duplicate State".to_string()]);
    assert_eq!(snapshot_names(&s), vec!["New Layer".to_string()], "the snapshot keeps the document's name");
}

#[test]
fn an_earlier_state_copy_and_a_named_copy_start_with_duplicate_state() {
    let mut s = document();
    s.execute("history.newDocument", json!({"state": 0})).unwrap();
    assert_eq!(entries(&s), vec!["Duplicate State".to_string()]);
    assert!(s.set_active(0));
    s.execute("history.newDocument", json!({"name": "Copy"})).unwrap();
    assert_eq!(entries(&s), vec!["Duplicate State".to_string()]);
    assert_eq!(snapshot_names(&s), vec!["Copy".to_string()]);
}

#[test]
fn the_pickers_copy_row_starts_with_duplicate_state() {
    let mut s = document();
    super::copy_row(&mut s, 1, None).unwrap();
    assert_eq!(entries(&s), vec!["Duplicate State".to_string()]);
}

#[test]
fn the_source_document_keeps_its_history() {
    let mut s = document();
    let before = entries(&s);
    s.execute("history.newDocument", json!({})).unwrap();
    assert!(s.set_active(0));
    assert_eq!(entries(&s), before);
}

#[test]
fn file_new_and_image_duplicate_keep_their_names() {
    let mut s = document();
    assert_eq!(entries(&s).first().map(String::as_str), Some("New"));
    s.execute("image.duplicate", json!({})).unwrap();
    assert_eq!(entries(&s), vec!["Duplicate Image".to_string()]);
}

#[test]
fn without_the_first_snapshot_the_copy_keeps_open() {
    let mut s = document();
    s.edit_prefs(|p| p.history_options.automatically_create_first_snapshot = false);
    s.execute("history.newDocument", json!({})).unwrap();
    assert_eq!(entries(&s), vec!["Open".to_string()]);
    assert!(s.set_active(0));
    super::copy_row(&mut s, 1, None).unwrap();
    assert_eq!(entries(&s), vec!["Open".to_string()]);
}
