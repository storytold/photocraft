//! #26971: OK in Select > Modify > Contract with a result that selects nothing warns "No pixels are selected." with OK
//! and "Don't show again" once the dialog has closed. The selection stays empty and the history step stays; a result that
//! still selects something, and the command run by a script, show nothing.

use craft::ui::dialog::{DialogId, StackDialog as _, StandardPrompt};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use photocraft_engine::prefs::{RESET_WARNING_DIALOGS, WARNING_DIALOG_KEYS};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::alerts;
use crate::new_layer_ui::testing::top;

const CONTRACT: &str = "select.modify.contract";
const PREF: &str = "select.modify.contract.noPixelsSelected";

/// A 400 x 300 document with the 20 x 20 px rectangle (190,140)-(210,160) selected, as measured in the reference.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 190, "y": 140, "width": 20, "height": 20})).unwrap();
    app
}

/// One pass of the dialog host, as a frame does.
fn pass(app: &mut PhotocraftApp) {
    crate::dialogs::testing::show(app);
}

/// Opens the Contract dialog from the menu; its fields load on the first pass.
fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, CONTRACT, json!({})).unwrap();
    let id = top(app);
    pass(app);
    id
}

/// Opens the dialog, sets the distance and "Apply effect at canvas bounds", and answers OK.
fn contract(app: &mut PhotocraftApp, radius: f64, at_bounds: bool) -> DialogId {
    let id = open(app);
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "radius", json!(radius)).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "applyAtCanvasBounds", json!(at_bounds)).unwrap();
    crate::dialogs::testing::confirm(app, id).unwrap();
    pass(app);
    id
}

fn warning(app: &PhotocraftApp) -> Option<&StandardPrompt> {
    app.framework.dialogs.get::<StandardPrompt>()
}

fn selected(app: &PhotocraftApp) -> bool {
    app.session.active().unwrap().doc.selection.is_some()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// Closes the warning with OK, ticking "Don't show again" first when `skip`.
fn close(app: &mut PhotocraftApp, skip: bool) {
    let ctx = app.ctx().clone();
    let id = warning(app).expect("the warning").id();
    if skip {
        app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(true)).unwrap();
    }
    crate::dialogs::testing::confirm(app, id).unwrap();
}

#[test]
fn contract_that_selects_nothing_warns_after_the_dialog_closes() {
    let mut app = app();
    let before = steps(&app);
    let form = contract(&mut app, 500.0, false);
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(form).is_none(), "the Contract dialog has closed");
    let prompt = warning(&app).expect("the warning opens");
    assert_eq!(prompt.shown_title(app.framework.host()), "Warning");
    assert_eq!(prompt.shown_message(app.framework.host()), "No pixels are selected.");
    assert_eq!(prompt.shown_buttons(app.framework.host()).into_iter().map(|(_, label)| label).collect::<Vec<_>>(), ["OK"]);
    assert_eq!(prompt.json_fields().unwrap()["skip"], json!(false), "with a \"Don't show again\" box");
    assert!(!selected(&app), "the selection stays empty");
    assert_eq!(steps(&app), before + 1, "the history step stays");
}

#[test]
fn the_dialog_remembers_the_distance_and_the_checkbox() {
    let mut app = app();
    contract(&mut app, 500.0, true);
    close(&mut app, false);
    let id = open(&mut app);
    let fields = serde_json::to_value(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().clone()).unwrap();
    assert_eq!(fields["radius"].as_f64(), Some(500.0), "{fields}");
    assert_eq!(fields["applyAtCanvasBounds"], Value::Bool(true), "{fields}");
}

#[test]
fn contract_that_leaves_something_selected_shows_nothing() {
    let mut app = app();
    contract(&mut app, 9.0, false);
    assert!(warning(&app).is_none());
    assert!(selected(&app));
}

#[test]
fn a_script_gets_the_reply_and_no_warning() {
    let mut app = app();
    assert_eq!(app.run(CONTRACT, json!({"radius": 10})).unwrap()["selected"], false);
    assert!(warning(&app).is_none(), "the command itself opens nothing");
    assert!(!selected(&app));
}

/// A playing action shows nothing, whether the step runs on its own or opens its dialog (a step dialog is not measured
/// in the reference, so it keeps today's behaviour).
#[test]
fn a_playing_action_shows_no_warning() {
    for dialog in [false, true] {
        let mut app = app();
        let mut action = Action::new("Empty", vec![ActionStep::new(CONTRACT, json!({"radius": 500}))]);
        if dialog {
            action.dialogs.insert(0);
        }
        app.session.actions_mut().list.push(action).unwrap();
        app.run("actions.play", json!({"action": "Empty"})).unwrap();
        pass(&mut app);
        if dialog {
            let id = top(&app);
            crate::dialogs::testing::confirm(&mut app, id).unwrap();
            pass(&mut app);
        }
        assert!(!selected(&app), "dialog: {dialog}");
        assert!(warning(&app).is_none(), "dialog: {dialog}");
    }
}

#[test]
fn dont_show_again_silences_it_until_reset_all_warning_dialogs() {
    assert!(WARNING_DIALOG_KEYS.contains(&PREF), "the reset finds the key");
    let mut app = app();
    contract(&mut app, 500.0, false);
    close(&mut app, true);
    assert!(alerts::dismissed(&app, PREF));

    app.run("edit.undo", json!({})).unwrap();
    contract(&mut app, 500.0, false);
    assert!(warning(&app).is_none(), "silenced while ticked");
    assert!(!selected(&app));

    app.run("edit.undo", json!({})).unwrap();
    assert!(app.run(RESET_WARNING_DIALOGS, json!({})).unwrap()["reset"].as_u64().unwrap() >= 1);
    contract(&mut app, 500.0, false);
    assert!(warning(&app).is_some(), "the reset brings the warning back");
}
