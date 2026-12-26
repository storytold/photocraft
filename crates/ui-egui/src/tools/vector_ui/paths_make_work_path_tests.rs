//! Make Path consumes the selection and replaces the Work Path in one step (#31561).

use crate::PhotocraftApp;
use serde_json::json;

#[test]
fn undo_make_path_restores_the_old_work_path_and_selection() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":64, "height":64})).unwrap();
    app.run("select.rect", json!({"x":2, "y":4, "width":22, "height":24})).unwrap();
    app.run("select.toWorkPath", json!({})).unwrap();
    let original = app.session.active().unwrap().doc.work_path.clone().unwrap();
    app.run("select.rect", json!({"x":32, "y":34, "width":12, "height":14})).unwrap();
    let before = app.session.active().unwrap().history.current_id();

    app.run("select.toWorkPath", json!({"tolerance":2.0})).unwrap();
    let state = app.session.active().unwrap();
    assert!(state.doc.selection.is_none());
    assert_ne!(state.doc.work_path.as_ref(), Some(&original));
    assert_eq!(app.ui.selected_path.as_deref(), Some("work"));
    assert_eq!(state.history.entries().last().map(String::as_str), Some("Make Path"));
    assert!(!app.session.is_enabled("select.toWorkPath"));

    app.run("edit.undo", json!({})).unwrap();
    let restored = app.session.active().unwrap();
    assert_eq!(restored.history.current_id(), before);
    assert!(restored.doc.selection.is_some());
    assert_eq!(restored.doc.work_path.as_ref(), Some(&original));
}
