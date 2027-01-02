//! #31843: Select > Inverse that leaves nothing selected warns "No pixels are selected." with OK and "Don't show
//! again"; an inverse that leaves something shows nothing, and a script gets a reply flag instead of a dialog.

use craft::ui::dialog::{StackDialog as _, StandardPrompt};
use photocraft_engine::prefs::{RESET_WARNING_DIALOGS, WARNING_DIALOG_KEYS};
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::alerts;
use crate::menus::invoke::INVERSE_NO_PIXELS_PREF;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app
}

fn menu(app: &mut PhotocraftApp) -> serde_json::Value {
    crate::menus::invoke(app, &egui::Context::default(), "select.inverse", json!({})).unwrap()
}

fn warned(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.get::<StandardPrompt>().is_some()
}

fn close(app: &mut PhotocraftApp, skip: bool) {
    let ctx = egui::Context::default();
    let id = app.framework.dialogs.get::<StandardPrompt>().expect("the warning").id();
    if skip {
        app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(true)).unwrap();
    }
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

#[test]
fn inverse_of_everything_warns_and_leaves_no_selection() {
    let mut app = app();
    app.run("select.all", json!({})).unwrap();
    assert_eq!(menu(&mut app), json!({"noPixels": true}));
    assert!(warned(&app), "the warning opens");
    let prompt = app.framework.dialogs.get::<StandardPrompt>().unwrap();
    assert_eq!(prompt.shown_title(app.framework.host()), "Warning");
    assert!(app.session.active().unwrap().doc.selection.is_none());
}

#[test]
fn inverse_that_leaves_something_shows_nothing() {
    let mut app = app();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    assert_eq!(menu(&mut app), json!(null));
    assert!(!warned(&app));
    assert!(app.session.active().unwrap().doc.selection.is_some());
}

#[test]
fn a_script_gets_the_flag_and_no_dialog() {
    let mut app = app();
    app.run("select.all", json!({})).unwrap();
    assert_eq!(app.run("select.inverse", json!({})).unwrap(), json!({"noPixels": true}));
    assert!(!warned(&app), "the command itself opens nothing");
}

/// A control client's menu call, synthetic input and a playing action get the flag in the reply and no dialog.
#[test]
fn a_menu_call_by_automation_gets_the_flag_and_no_dialog() {
    for set in [
        |a: &mut PhotocraftApp| a.control_invoked = true,
        |a: &mut PhotocraftApp| a.automation_input = true,
        |a: &mut PhotocraftApp| a.programmatic_playback = true,
    ] {
        let mut app = app();
        app.run("select.all", json!({})).unwrap();
        set(&mut app);
        assert_eq!(menu(&mut app), json!({"noPixels": true}));
        assert!(!warned(&app), "no dialog for automation");
    }
}

/// The control channel's own `ui.menu.invoke` sets the flag the menu route reads: its call gets the reply and no dialog.
#[test]
fn a_control_clients_ui_menu_invoke_opens_no_dialog() {
    let mut app = app();
    app.run("select.all", json!({})).unwrap();
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.menu.invoke", json!({"id": "select.inverse"}));
    let crate::control::Reply::Done(reply) = crate::control::handle(&mut app, &ctx, &request) else { panic!("expected an immediate reply") };
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(!warned(&app), "no dialog for a control client: {reply}");
    assert!(app.session.active().unwrap().doc.selection.is_none(), "the inverse ran");
}

#[test]
fn dont_show_again_silences_it_until_reset_all_warning_dialogs() {
    assert!(WARNING_DIALOG_KEYS.contains(&INVERSE_NO_PIXELS_PREF), "the reset finds the key");
    let mut app = app();
    app.run("select.all", json!({})).unwrap();
    menu(&mut app);
    close(&mut app, true);
    assert!(alerts::dismissed(&app, INVERSE_NO_PIXELS_PREF));

    app.run("edit.undo", json!({})).unwrap();
    menu(&mut app);
    assert!(!warned(&app), "silenced while ticked");

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.run(RESET_WARNING_DIALOGS, json!({})).unwrap()["reset"], 1);
    menu(&mut app);
    assert!(warned(&app), "the reset brings the warning back");
}
