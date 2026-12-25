//! #29985: File > Close Others is enabled exactly when more than one document is open, as in the reference. With one
//! document its shortcut closes nothing and writes no error; with several it closes all but the active one, as before.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::{PhotocraftApp, Services};

fn enabled(app: &PhotocraftApp) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::row(&rows, "file.closeOthers").expect("File > Close Others").enabled
}

fn new_doc(app: &mut PhotocraftApp, name: &str) {
    app.run("file.new", json!({"width": 40, "height": 30, "name": name})).unwrap();
}

#[test]
fn close_others_needs_more_than_one_document() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    assert!(!enabled(&app), "no document: greyed");
    new_doc(&mut app, "One");
    assert!(!enabled(&app), "one document: greyed");
    assert!(!crate::menus::is_enabled(&app, "file.closeOthers"));
    // A bare menu click over the control channel is refused with this reason, so it names the cause.
    assert!(crate::shortcut_dispatch::disabled_reason(&app, "file.closeOthers").contains("one document"));
    new_doc(&mut app, "Two");
    new_doc(&mut app, "Three");
    assert!(enabled(&app), "three documents: enabled");
    app.run("file.closeOthers", json!({})).unwrap();
    assert_eq!(app.session.documents().len(), 1, "all but the active one are closed");
    assert!(!enabled(&app), "down to one document: greyed again");
}

#[test]
fn the_shortcut_is_quiet_with_one_document() {
    let mut harness = app_harness(PhotocraftApp::new(photocraft_engine::Session::new(), Services::default()));
    tap(&mut harness, Key::P, Modifiers::COMMAND | Modifiers::ALT);
    assert!(harness.state().ui.status_error, "with no document the shortcut still says why it does nothing");

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    new_doc(&mut app, "One");
    let mut harness = app_harness(app);
    tap(&mut harness, Key::P, Modifiers::COMMAND | Modifiers::ALT);
    let app = harness.state();
    assert_eq!(app.session.documents().len(), 1, "nothing is closed");
    assert!(!app.ui.status_error, "no error: {}", app.ui.status);
}

#[test]
fn the_engine_command_keeps_running_with_one_document() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    new_doc(&mut app, "One");
    // Recorded and automated steps go through the engine, which keeps today's behaviour: nothing to close, no error.
    assert!(app.run("file.closeOthers", json!({})).is_ok());
    assert_eq!(app.session.documents().len(), 1);
}
