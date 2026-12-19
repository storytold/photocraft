//! #19983: a document opened and closed between two frames counts as a new document for the Home screen.

use serde_json::json;

use crate::PhotocraftApp;

fn app(auto_show: bool) -> Box<PhotocraftApp> {
    let mut session = photocraft_engine::Session::new();
    session.edit_prefs(|prefs| prefs.general.auto_show_home_screen = auto_show);
    PhotocraftApp::new(session, crate::Services::default())
}

/// Opens a document and closes it again with no frame in between, as two scripted calls in a row can.
fn open_and_close(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("file.close", json!({"document": 0})).unwrap();
    assert!(app.session.documents().is_empty());
}

#[test]
fn an_automatic_home_left_on_after_auto_show_is_turned_off_goes_with_a_document_opened_between_frames() {
    let mut app = app(true);
    assert!(app.home_screen_up());
    app.session.edit_prefs(|prefs| prefs.general.auto_show_home_screen = false);
    assert!(app.home_screen_up(), "#19554: the visible Home stays when auto-show is turned off");
    open_and_close(&mut app);
    assert!(!app.home_screen_up(), "the document left Home, so the empty workspace shows with auto-show off");
}

#[test]
fn an_empty_workspace_escape_is_cleared_by_a_document_opened_between_frames() {
    let mut app = app(true);
    assert!(app.home_screen_up());
    app.ui.chrome.dismiss_home(0);
    assert!(!app.home_screen_up());
    open_and_close(&mut app);
    assert!(app.home_screen_up(), "closing the last document starts at Home again, as it does a frame later");
}
