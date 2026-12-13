//! #14152: real Print/Done settings ownership without invoking an OS print backend.
use super::*;
use photocraft_doc::{DocId, PrintSettings};
use std::sync::Arc;

fn document(s: &mut Session, name: &str) -> DocId {
    s.execute("file.new", json!({"width": 6, "height": 4, "name": name, "background": "#ffffff"})).unwrap();
    let st = s.active_mut().unwrap();
    st.saved_revision = st.revision;
    st.doc.id
}

fn session() -> Session {
    let mut s = crate::session();
    document(&mut s, "First");
    s
}

#[test]
fn two_documents_keep_layout_while_global_choices_follow_the_last_job() {
    let mut s = session();
    remember_print(
        &mut s,
        &json!({"center": false, "left": 1.25, "top": -0.5, "scale": 137.25,
        "cornerCropMarks": true, "emulsionDown": true, "bleed": 0.01, "printer": "First printer", "intent": "perceptual"}),
    )
    .unwrap();
    document(&mut s, "Second");
    let second = print_dialog_settings(&s);
    assert_eq!(second["center"], true);
    assert_eq!(second["scale"], 100.0);
    assert_eq!(second["left"], 0.0);
    assert_eq!(second["bleed"], 0.0);
    assert_eq!(second["cornerCropMarks"], false);
    assert_eq!(second["printer"], "First printer");
    remember_print(&mut s, &json!({"scale": 75.0, "printer": "Second printer", "intent": "relative"})).unwrap();
    s.set_active(0);
    let first = print_dialog_settings(&s);
    assert_eq!(first["scale"], 137.25);
    assert_eq!(first["left"], 1.25);
    assert_eq!(first["top"], -0.5);
    assert_eq!(first["emulsionDown"], true);
    assert_eq!(first["printer"], "Second printer");
    assert_eq!(first["intent"], "relative");
}

#[test]
fn global_only_and_unchanged_done_leave_clean_document_revision_and_arc_untouched() {
    let mut s = session();
    let before = s.active().unwrap().doc.clone();
    let revision = s.active().unwrap().revision;
    let history = s.active().unwrap().history.entries();
    remember_print(&mut s, &json!({"printer": "Office", "colorHandling": "printerManages", "intent": "relative", "bpc": false, "units": "mm"})).unwrap();
    remember_print(&mut s, &json!({"printer": "Office", "center": true, "scale": 100.0})).unwrap();
    let st = s.active().unwrap();
    assert!(!st.is_dirty());
    assert_eq!(st.revision, revision);
    assert_eq!(st.history.entries(), history);
    assert!(Arc::ptr_eq(&st.doc, &before));
}

#[test]
fn changed_done_is_one_pixel_neutral_revision_without_history_and_same_done_is_noop() {
    let mut s = session();
    let revision = s.active().unwrap().revision;
    let history = s.active().unwrap().history.entries();
    let params = json!({"center": false, "left": 1.0, "scale": 75.0});
    remember_print(&mut s, &params).unwrap();
    let changed = s.active().unwrap().doc.clone();
    let st = s.active().unwrap();
    assert!(st.is_dirty());
    assert_eq!(st.revision, revision + 1);
    assert_eq!(st.last_damage, Some(photocraft_geom::Rect::EMPTY));
    assert_eq!(st.history.entries(), history);
    remember_print(&mut s, &params).unwrap();
    assert_eq!(s.active().unwrap().revision, revision + 1);
    assert!(Arc::ptr_eq(&changed, &s.active().unwrap().doc));
}

#[test]
fn undo_redo_and_history_snapshot_retain_live_print_choices() {
    let mut s = session();
    let snapshot = s.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].clone();
    s.execute("layer.new.layer", json!({"name": "Image edit"})).unwrap();
    remember_print(&mut s, &json!({"scale": 75.0, "labels": true})).unwrap();
    let settings = s.active().unwrap().doc.print_settings;
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.print_settings, settings);
    assert!(s.redo());
    assert_eq!(s.active().unwrap().doc.print_settings, settings);
    s.execute("history.selectSnapshot", json!({"snapshot": snapshot})).unwrap();
    assert_eq!(s.active().unwrap().doc.print_settings, settings);
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.print_settings, settings);
}

#[test]
fn remembering_does_not_drop_existing_redo_and_reset_updates_the_owned_record() {
    let mut s = session();
    s.execute("layer.new.layer", json!({"name": "Image edit"})).unwrap();
    assert!(s.undo());
    let redo = s.active().unwrap().history.redo_labels().count();
    remember_print(&mut s, &json!({"scale": 75.0})).unwrap();
    assert_eq!(s.active().unwrap().history.redo_labels().count(), redo);
    remember_print(&mut s, &json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.print_settings, Some(PrintSettings::default()));
    assert!(s.redo());
    assert_eq!(s.active().unwrap().doc.print_settings, Some(PrintSettings::default()));
}

#[test]
fn action_group_does_not_turn_print_only_change_into_history_or_mark_it_clean() {
    let mut s = session();
    s.prefs.edit(|prefs| prefs.actions.create_single_history_state = true);
    let history = s.active().unwrap().history.entries();
    crate::action_history::begin(&mut s, "Settings");
    crate::action_history::before_edit(&mut s);
    remember_print(&mut s, &json!({"scale": 75.0})).unwrap();
    crate::action_history::finish(&mut s);
    assert_eq!(s.active().unwrap().history.entries(), history);
    assert!(s.active().unwrap().is_dirty());
    assert_eq!(s.active().unwrap().doc.print_settings.unwrap().scale, 75.0);
}

#[test]
fn captured_print_origin_cannot_mutate_another_active_document() {
    let mut s = session();
    let first = s.active().unwrap().doc.id;
    document(&mut s, "Second");
    let second = s.active().unwrap().doc.clone();
    per_document::remember(&mut s, Some(first), &json!({"scale": 75.0})).unwrap();
    assert_eq!(s.documents()[0].doc.print_settings.unwrap().scale, 75.0);
    assert!(Arc::ptr_eq(&second, &s.active().unwrap().doc));
    per_document::remember(&mut s, Some(DocId::fresh()), &json!({"scale": 50.0, "printer": "Office"})).unwrap();
    assert!(Arc::ptr_eq(&second, &s.active().unwrap().doc));
    assert_eq!(print_dialog_settings(&s)["printer"], "Office");
}

#[test]
fn malformed_done_or_failed_print_cannot_partly_change_document_or_preferences() {
    let mut s = session();
    let before = s.active().unwrap().doc.clone();
    let revision = s.active().unwrap().revision;
    let preferences = s.prefs().dialogs.clone();
    assert!(remember_print(&mut s, &json!({"scale": "bad", "printer": "Do not store"})).is_err());
    assert!(remember_print(&mut s, &json!({"scale": -1.0, "printer": "Do not store"})).is_err());
    assert!(s.execute("file.print", json!({"scale": 75.0, "send": false})).is_err());
    assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().revision, revision);
    assert_eq!(s.prefs().dialogs, preferences);
}

#[test]
fn reloaded_global_preferences_cannot_seed_another_documents_placement() {
    let mut source = session();
    remember_print(&mut source, &json!({"scale": 75.0, "left": 1.0, "printer": "Office"})).unwrap();
    let preferences = source.prefs().clone();
    let mut reopened = session();
    reopened.prefs.edit(|prefs| *prefs = preferences);
    let seed = print_dialog_settings(&reopened);
    assert_eq!(seed["scale"], 100.0);
    assert_eq!(seed["left"], 0.0);
    assert_eq!(seed["printer"], "Office");
    assert_eq!(per_document::seed_one_copy(&reopened)["scale"], 75.0, "never-printed One Copy retains its legacy fallback");
}
