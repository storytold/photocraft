//! #31272: each open document keeps its own selected note.

use serde_json::json;

use super::*;

/// A new document with `n` notes, each made as a click with the Note tool makes it: the last one is selected.
fn document_with_notes(app: &mut PhotocraftApp, n: u32) {
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    for i in 0..n {
        create_note(app, f64::from(10 + 40 * i), 20.0).unwrap();
    }
}

#[test]
fn each_document_keeps_its_own_selected_note() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    document_with_notes(&mut app, 2);
    document_with_notes(&mut app, 3);
    document_with_notes(&mut app, 0);
    assert_eq!(selected_note(&app), None, "a document without notes has none selected");

    assert!(app.session.set_active(0));
    assert_eq!(selected_note(&app), Some(1), "the first document still has its second note");
    assert!(app.session.set_active(1));
    assert_eq!(selected_note(&app), Some(2), "the second document still has its third note");

    // A document that arrives with notes does not take over another document's selection.
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    for x in [10, 50, 90] {
        app.run("notes.add", json!({"x": x, "y": 20})).unwrap();
    }
    assert_eq!(selected_note(&app), None);
}
