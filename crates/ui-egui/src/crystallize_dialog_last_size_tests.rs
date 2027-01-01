//! #27720: the Crystallize dialog opens with the cell size of the last run, also of one from a script or an action, as
//! in the reference application. Cancel and a failed run remember nothing, and only the size is remembered.

use std::time::{Duration, Instant};

use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set, top};

const CRYSTALLIZE: &str = "filter.pixelate.crystallize";

/// A painted layer on a 64x48 document.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "transparent"})).unwrap();
    app.run("edit.fill", json!({"color": "#cc3311"})).unwrap();
    app
}

fn open(app: &mut PhotocraftApp, command: &str) -> craft::ui::dialog::DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, command, json!({})).unwrap();
    // The form loads its remembered values when it first shows.
    crate::dialogs::testing::show(app);
    top(app)
}

/// The number `field` shows when the dialog of `command` opens from the menu; the dialog is cancelled again.
fn opens_with(app: &mut PhotocraftApp, command: &str, field: &str) -> Option<f64> {
    let id = open(app, command);
    let value = fields(app, id).number(field);
    cancel(app, id);
    value
}

fn cancel(app: &mut PhotocraftApp, id: craft::ui::dialog::DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(app, &ctx, id).unwrap();
}

/// Steps frames until no job runs.
fn land(app: &mut PhotocraftApp) {
    let (ctx, start) = (app.ctx().clone(), Instant::now());
    while app.session.has_jobs() && start.elapsed() < Duration::from_secs(60) {
        crate::jobs_ui::tick(app, &ctx);
        std::thread::sleep(Duration::from_millis(1));
    }
    // One more frame takes the event of a job that ended between frames.
    crate::jobs_ui::tick(app, &ctx);
    assert!(!app.session.has_jobs(), "the jobs ended");
}

/// The size a script without one runs with.
fn scripted(app: &mut PhotocraftApp) -> Option<f64> {
    app.background_jobs = false;
    reply_size(&app.run(CRYSTALLIZE, json!({})).unwrap())
}

fn reply_size(reply: &Value) -> Option<f64> {
    reply["filter"]["cellSize"].as_f64()
}

#[test]
fn the_dialog_opens_with_the_size_a_script_or_an_action_ran_with() {
    let mut app = app();
    assert_eq!(opens_with(&mut app, CRYSTALLIZE, "cellSize"), Some(10.0), "the first opening");
    app.run(CRYSTALLIZE, json!({"cellSize": 7, "seed": 37})).unwrap();
    assert_eq!(opens_with(&mut app, CRYSTALLIZE, "cellSize"), Some(7.0));
    assert_eq!(opens_with(&mut app, CRYSTALLIZE, "seed"), Some(0.0), "the seed is not remembered");
    app.session.actions_mut().list.push(Action::new("Cells", vec![ActionStep::new(CRYSTALLIZE, json!({"cellSize": 31}))])).unwrap();
    app.run("actions.play", json!({"action": "Cells"})).unwrap();
    assert_eq!(opens_with(&mut app, CRYSTALLIZE, "cellSize"), Some(31.0));
}

/// The desktop app runs filters in the background: the run is remembered when its job lands.
#[test]
fn a_run_that_finishes_in_the_background_is_remembered_too() {
    let mut app = app();
    app.background_jobs = true;
    app.run(CRYSTALLIZE, json!({"cellSize": 7})).unwrap();
    land(&mut app);
    assert!(app.session.journal.iter().any(|(id, _)| id == CRYSTALLIZE), "the job landed");
    assert_eq!(opens_with(&mut app, CRYSTALLIZE, "cellSize"), Some(7.0));
}

/// The journal holds only the entry of a Conditional, not the Crystallize its branch ran.
#[test]
fn a_size_used_inside_a_conditional_is_remembered_too() {
    let mut app = app();
    app.run(CRYSTALLIZE, json!({"cellSize": 7})).unwrap();
    app.session.actions_mut().list.push(Action::new("Cells", vec![ActionStep::new(CRYSTALLIZE, json!({"cellSize": 31}))])).unwrap();
    app.background_jobs = false;
    let journal_from = app.session.journal.len();
    app.session.execute("actions.conditional", json!({"if": "always", "then": "Cells"})).unwrap();
    assert!(!app.session.journal[journal_from..].iter().any(|(id, _)| id == CRYSTALLIZE), "the branch's run is not in the journal");
    crate::filter_dialog::remember_runs(&mut app, journal_from);
    assert_eq!(opens_with(&mut app, CRYSTALLIZE, "cellSize"), Some(31.0));
    assert_eq!(scripted(&mut app), Some(31.0));
}

/// The dialog holds whole sizes, so it opens with the whole number nearest to the size that ran. The script runs with
/// the nearest whole size itself (#27718), so the dialog shows the size that ran.
#[test]
fn a_fraction_is_remembered_as_the_nearest_whole_size() {
    let mut app = app();
    let used = reply_size(&app.run(CRYSTALLIZE, json!({"cellSize": 10.6})).unwrap());
    assert_eq!(used, Some(11.0), "the script runs with the nearest whole size");
    assert_eq!(opens_with(&mut app, CRYSTALLIZE, "cellSize"), used, "the dialog shows the size that ran");
}

#[test]
fn a_script_without_a_size_uses_the_one_last_confirmed_in_the_dialog() {
    let mut app = app();
    let id = open(&mut app, CRYSTALLIZE);
    set(&mut app, id, "cellSize", json!(25)).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(reply_size(&app.run(CRYSTALLIZE, json!({})).unwrap()), Some(25.0));
    assert_eq!(opens_with(&mut app, CRYSTALLIZE, "cellSize"), Some(25.0));
}

#[test]
fn cancel_and_a_failed_run_remember_nothing() {
    let mut app = app();
    app.run(CRYSTALLIZE, json!({"cellSize": 7})).unwrap();
    let id = open(&mut app, CRYSTALLIZE);
    set(&mut app, id, "cellSize", json!(40)).unwrap();
    cancel(&mut app, id);
    assert_eq!(opens_with(&mut app, CRYSTALLIZE, "cellSize"), Some(7.0), "after Cancel");
    app.run("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    app.run(CRYSTALLIZE, json!({"cellSize": 50})).expect_err("the layer is locked");
    app.run("layer.setProps", json!({"locks": {"pixels": false}})).unwrap();
    assert_eq!(opens_with(&mut app, CRYSTALLIZE, "cellSize"), Some(7.0), "after a failed run");
}

/// OK in the desktop app only starts the job, so what the dialog and a script remember waits for its end.
#[test]
fn a_dialog_run_in_the_background_is_remembered_when_it_lands_and_not_when_it_is_cancelled() {
    for (cancelled, size) in [(true, 7.0), (false, 40.0)] {
        let mut app = app();
        app.run(CRYSTALLIZE, json!({"cellSize": 7})).unwrap();
        app.background_jobs = true;
        let id = open(&mut app, CRYSTALLIZE);
        set(&mut app, id, "cellSize", json!(40)).unwrap();
        crate::dialogs::testing::confirm(&mut app, id).unwrap();
        assert!(app.session.has_jobs(), "OK started a job");
        if cancelled {
            app.session.cancel_all_jobs();
        }
        land(&mut app);
        assert_eq!(opens_with(&mut app, CRYSTALLIZE, "cellSize"), Some(size), "the dialog, cancelled: {cancelled}");
        assert_eq!(scripted(&mut app), Some(size), "a script, cancelled: {cancelled}");
    }
}

/// The step dialog of a playing action waits for its job itself, outside the frame that lands the others.
#[test]
fn a_step_dialog_of_a_playing_action_is_remembered_too() {
    let mut app = app();
    app.background_jobs = true;
    let mut action = Action::new("Cells", vec![ActionStep::new(CRYSTALLIZE, json!({"cellSize": 5}))]);
    action.dialogs.insert(0);
    app.session.actions_mut().list.push(action).unwrap();
    app.run("actions.play", json!({"action": "Cells"})).unwrap();
    crate::dialogs::testing::show(&mut app);
    let id = top(&app);
    set(&mut app, id, "cellSize", json!(40)).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    land(&mut app);
    assert_eq!(opens_with(&mut app, CRYSTALLIZE, "cellSize"), Some(40.0));
}

/// Not measured for the neighbours, so their dialogs keep opening with what was last confirmed in them. Pointillize
/// follows its runs since #31661, so Mosaic stands for them.
#[test]
fn a_scripted_mosaic_leaves_its_dialog_alone() {
    let mut app = app();
    let before = opens_with(&mut app, "filter.pixelate.mosaic", "cellSize");
    app.run("filter.pixelate.mosaic", json!({"cellSize": 44})).unwrap();
    assert_eq!(opens_with(&mut app, "filter.pixelate.mosaic", "cellSize"), before);
}
