//! #31935: the Shear dialog opens with the values of the last run, also of one from a script or an action.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const COMMAND: &str = "filter.distort.shear";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "transparent"})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    app
}

/// Opens the dialog, sets `values` in it and presses OK.
fn ok(app: &mut PhotocraftApp, values: &Value) {
    let ctx = app.ctx().clone();
    let id = crate::filter_dialog::open(app, COMMAND).expect("the dialog opens");
    for (key, value) in values.as_object().unwrap() {
        app.framework.dialogs.set_json_field(&ctx, id, key, value.clone()).unwrap();
    }
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// The fields of `keys` in a freshly opened dialog; it is cancelled then.
fn shown(app: &mut PhotocraftApp, keys: &[&str]) -> Value {
    let ctx = app.ctx().clone();
    let id = crate::filter_dialog::open(app, COMMAND).expect("the dialog opens");
    let all = serde_json::to_value(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields()).unwrap();
    crate::dialogs::cancel(app, &ctx, id).unwrap();
    keys.iter().map(|key| ((*key).to_owned(), all[*key].clone())).collect::<serde_json::Map<_, _>>().into()
}

/// Whether `shown` has all `want`, a number in either notation.
fn holds(shown: &Value, want: &Value) -> bool {
    want.as_object().unwrap().iter().all(|(key, want)| shown[key] == *want || shown[key].as_f64().is_some_and(|n| Some(n) == want.as_f64()))
}

#[track_caller]
fn assert_opens_with(app: &mut PhotocraftApp, want: &Value, when: &str) {
    let keys: Vec<&str> = want.as_object().unwrap().keys().map(String::as_str).collect();
    let got = shown(app, &keys);
    assert!(holds(&got, want), "{COMMAND} {when}: {got}, not {want}");
}

fn confirmed() -> Value {
    json!({"amount": 50, "undefinedAreas": "repeat"})
}

fn scripted() -> Value {
    json!({"amount": 30, "undefinedAreas": "wrap"})
}

#[test]
fn the_dialog_opens_with_the_values_of_a_scripted_run() {
    let mut app = app();
    ok(&mut app, &confirmed());
    assert_opens_with(&mut app, &confirmed(), "after OK");
    app.run(COMMAND, scripted()).unwrap();
    assert_opens_with(&mut app, &scripted(), "after a script");
    // A value that is left out keeps the remembered one.
    app.run(COMMAND, json!({})).unwrap();
    assert_opens_with(&mut app, &scripted(), "after a script without values");
    ok(&mut app, &confirmed());
    assert_opens_with(&mut app, &confirmed(), "after OK again");
}

#[test]
fn a_run_in_the_background_counts_when_it_has_finished() {
    let mut app = app();
    ok(&mut app, &confirmed());
    app.background_jobs = true;
    app.run(COMMAND, scripted()).unwrap();
    assert!(app.session.has_jobs(), "the filter runs in the background");
    let ctx = app.ctx().clone();
    // A busy test runner can take long, and the test's own time limit catches a job that never ends.
    while app.session.has_jobs() {
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_opens_with(&mut app, &scripted(), "after a job");
}

#[test]
fn a_played_action_counts_and_a_refused_run_or_a_cancelled_dialog_does_not() {
    let mut app = app();
    app.run("actions.record", json!({"name": "Bend"})).unwrap();
    app.run(COMMAND, scripted()).unwrap();
    app.run("actions.stop", json!({})).unwrap();
    ok(&mut app, &confirmed());

    let ctx = app.ctx().clone();
    let id = crate::filter_dialog::open(&mut app, COMMAND).unwrap();
    for (key, value) in scripted().as_object().unwrap() {
        app.framework.dialogs.set_json_field(&ctx, id, key, value.clone()).unwrap();
    }
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert_opens_with(&mut app, &confirmed(), "after Cancel");
    app.run("layer.setProps", json!({"locks": {"all": true}})).unwrap();
    assert!(app.run(COMMAND, scripted()).is_err(), "a locked layer refuses the run");
    app.run("layer.setProps", json!({"locks": {"all": false}})).unwrap();
    assert_opens_with(&mut app, &confirmed(), "after a refused run");

    let list = &app.session.actions().list;
    let bend = (0..64).find(|&i| list.action(i).is_some_and(|a| a.name == "Bend")).unwrap();
    crate::panels::actions::runner::play_targets(&mut app, &[bend], 0, 0).unwrap();
    assert_opens_with(&mut app, &scripted(), "after an action");
}

#[test]
fn a_smart_filter_shows_its_own_values() {
    let mut app = app();
    app.run(COMMAND, scripted()).unwrap();
    let ctx = app.ctx().clone();
    let id = crate::filter_dialog::open_smart_edit(&mut app, COMMAND, confirmed().as_object().unwrap(), Value::Null).unwrap();
    let all = serde_json::to_value(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields()).unwrap();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert!(holds(&all, &confirmed()), "{COMMAND}: {all}, not {}", confirmed());
}

/// Not measured, so as today: a run with a `points` curve and no Amount leaves Amount as it was.
#[test]
fn a_scripted_curve_leaves_amount_as_it_was() {
    let mut app = app();
    ok(&mut app, &confirmed());
    app.run(COMMAND, json!({"points": [[0.0, 0.0], [0.5, 0.3], [1.0, 0.0]]})).unwrap();
    assert_opens_with(&mut app, &confirmed(), "after a run with points");
    // The curve shapes the result, so an Amount passed with it did not, and a run that Amount shapes is remembered.
    app.run(COMMAND, json!({"points": [[0.0, 0.0], [0.5, 0.3], [1.0, 0.0]], "amount": 30, "undefinedAreas": "wrap"})).unwrap();
    assert_opens_with(&mut app, &json!({"amount": 50, "undefinedAreas": "wrap"}), "after a run with points and an amount");
    app.run(COMMAND, scripted()).unwrap();
    assert_opens_with(&mut app, &scripted(), "after a run with an amount only");
}

/// A Conditional replaces its branch's runs in the journal by its own entry; the dialog still follows the run.
#[test]
fn a_run_inside_a_conditional_counts() {
    let mut app = app();
    ok(&mut app, &confirmed());
    app.session.actions_mut().list.push(Action::new("Bend", vec![ActionStep::new(COMMAND, scripted())])).unwrap();
    app.background_jobs = false;
    let from = app.session.journal.len();
    app.session.execute("actions.conditional", json!({"if": "always", "then": "Bend"})).unwrap();
    assert!(!app.session.journal[from..].iter().any(|(id, _)| id == COMMAND), "the branch's run is not in the journal");
    crate::filter_dialog::remember_runs(&mut app, from);
    assert_opens_with(&mut app, &scripted(), "after a Conditional");
}
