//! #14022: Proof Colors and Gamut Warning only change how the image is shown, so the menu gate
//! (the native menu bar's shortcuts, menu clicks and automation) lets them through while a dialog
//! such as Levels is open, as it does the zoom commands.

use craft::keymap::CommandRef;
use serde_json::json;

use crate::PhotocraftApp;

fn app_with_dialog() -> Box<PhotocraftApp> {
    let mut session = photocraft_engine::Session::new();
    assert!(session.execute("file.new", json!({"width": 64, "height": 64, "background": "white"})).is_ok());
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    let ctx = app.ctx().clone();
    assert!(crate::menus::invoke(&mut app, &ctx, "image.imageSize", json!({})).is_ok());
    assert!(app.dialog_open(), "the Image Size dialog is up");
    app
}

#[test]
fn the_view_only_proof_commands_pass_the_gate_behind_a_dialog() {
    let app = app_with_dialog();
    for id in ["view.proofColors", "view.gamutWarning"] {
        assert!(crate::menus::allows(&app, &CommandRef::new(id)), "{id} stays available behind a dialog");
    }
}

#[test]
fn a_dialog_still_refuses_commands_that_change_the_document() {
    let app = app_with_dialog();
    for id in ["image.imageRotation.90cw", "view.proofSetup"] {
        assert!(!crate::menus::allows(&app, &CommandRef::new(id)), "{id} stays refused behind a dialog");
    }
}
