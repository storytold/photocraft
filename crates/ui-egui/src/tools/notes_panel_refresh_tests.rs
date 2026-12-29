//! #31271: the Notes panel follows a canvas click on another note, and a switch of documents, at once.

use serde_json::json;

use super::*;
use crate::panels::region_versions::panel;

/// A new document with `n` notes, each made as a click with the Note tool makes it: the last one is selected.
fn document_with_notes(app: &mut PhotocraftApp, n: u32) {
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    for i in 0..n {
        create_note(app, f64::from(10 + 40 * i), 20.0).unwrap();
    }
}

fn version(app: &PhotocraftApp) -> u64 {
    panel(app, NOTES)
}

/// A click on a note runs no command: it only sets the selected note. The panel's picture has to follow.
#[test]
fn a_click_on_another_note_changes_the_panels_version() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    document_with_notes(&mut app, 3);
    select_note(&mut app, Some(0));
    let first = version(&app);
    assert_eq!(version(&app), first, "nothing changed: the picture is replayed");
    select_note(&mut app, Some(1));
    assert_ne!(version(&app), first, "note 2 is selected");
    select_note(&mut app, Some(0));
    assert_eq!(version(&app), first, "back on note 1");
}

/// Two documents with the same notes and the same selection differ only in which one is active.
#[test]
fn switching_documents_changes_the_panels_version() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    document_with_notes(&mut app, 2);
    document_with_notes(&mut app, 2);
    assert!(app.session.set_active(0));
    let first = version(&app);
    assert!(app.session.set_active(1));
    assert_ne!(version(&app), first, "the second document is active");
}
