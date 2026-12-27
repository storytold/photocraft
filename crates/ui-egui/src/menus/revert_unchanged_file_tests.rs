//! #29981: File > Revert is greyed, and F12 quiet, while the document has no change to take back.

use serde_json::json;

use crate::PhotocraftApp;

/// A document that was just opened from a file.
fn app(folder: &tempfile::TempDir) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let path = folder.path().join("saved.png");
    std::fs::write(&path, photocraft_io::export(&app.session.active().unwrap().doc, "saved.png", &Default::default()).unwrap().bytes).unwrap();
    app.session.active_mut().unwrap().path = Some(path.to_string_lossy().into_owned());
    app
}

fn enabled(app: &PhotocraftApp) -> bool {
    super::is_enabled(app, "file.revert")
}

/// Presses the shortcut's command and returns the steps it added and what the status bar says.
fn press(app: &mut PhotocraftApp) -> (usize, String) {
    let ctx = app.ctx().clone();
    app.ui.status.clear();
    app.ui.status_error = false;
    let before = app.session.active().unwrap().history.past_len();
    crate::shortcut_dispatch::dispatch(app, &ctx, "file.revert");
    (app.session.active().unwrap().history.past_len() - before, app.ui.status.clone())
}

#[test]
fn revert_is_greyed_until_there_is_a_change_and_again_after_it() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = app(&folder);
    assert!(!enabled(&app), "unchanged");
    assert_eq!(press(&mut app), (0, String::new()), "the key is quiet");
    assert!(!app.ui.status_error);
    assert!(crate::shortcut_dispatch::disabled_reason(&app, "file.revert").contains("no changes"), "a script is told why");

    app.run("layer.new.layer", json!({})).unwrap();
    assert!(enabled(&app), "changed");
    app.run("edit.undo", json!({})).unwrap();
    assert!(enabled(&app), "undone back to the state of the file");
    app.run("edit.redo", json!({})).unwrap();
    // A recorded or scripted step still runs without a change.
    app.run("file.revert", json!({})).unwrap();
    assert!(!enabled(&app), "reverted");
    app.run("file.revert", json!({})).expect("a scripted Revert of an unchanged document");
    app.run("layer.new.layer", json!({})).unwrap();
    assert!(enabled(&app), "changed again");
}

#[test]
fn a_file_that_is_gone_is_named() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = app(&folder);
    std::fs::remove_file(folder.path().join("saved.png")).unwrap();
    assert!(!enabled(&app));
    let status = press(&mut app).1;
    assert!(status.contains("saved.png") && !status.contains("no changes"), "{status}");
}

#[test]
fn a_document_that_was_never_saved_stays_greyed_and_says_why() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    for _ in 0..2 {
        assert!(!enabled(&app));
        assert!(press(&mut app).1.contains("never been saved"), "{}", app.ui.status);
        app.run("layer.new.layer", json!({})).unwrap();
    }
}
