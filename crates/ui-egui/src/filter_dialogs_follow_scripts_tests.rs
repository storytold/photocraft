//! #31643, #31800, #32056, #32310: the dialogs of Pinch, Ripple, Spherize and Twirl open with the values of the last run,
//! also of one from a script or an action.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_engine::actions_cmds::ActionsExt;
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// Each filter with values for OK in its dialog and others for a script.
fn filters() -> [(&'static str, Value, Value); 4] {
    [
        ("filter.distort.pinch", json!({"amount": 21}), json!({"amount": 33})),
        ("filter.distort.ripple", json!({"amount": 250, "size": "medium"}), json!({"amount": -77, "size": "large"})),
        ("filter.distort.spherize", json!({"amount": -40, "mode": "verticalOnly"}), json!({"amount": 33, "mode": "normal"})),
        ("filter.distort.twirl", json!({"angle": 21}), json!({"angle": -77})),
    ]
}

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "transparent"})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    app
}

fn open(app: &mut PhotocraftApp, command: &str) -> DialogId {
    crate::filter_dialog::open(app, command).expect("the dialog opens")
}

fn set(app: &mut PhotocraftApp, id: DialogId, values: &Value) {
    let ctx = app.ctx().clone();
    for (key, value) in values.as_object().unwrap() {
        app.framework.dialogs.set_json_field(&ctx, id, key, value.clone()).unwrap();
    }
}

/// Runs the filter from its dialog with `values`.
fn ok(app: &mut PhotocraftApp, command: &str, values: &Value) {
    let ctx = app.ctx().clone();
    let id = open(app, command);
    set(app, id, values);
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// The dialog's fields that `values` has.
fn fields(app: &PhotocraftApp, id: DialogId, values: &Value) -> Value {
    let all = serde_json::to_value(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields()).unwrap();
    values.as_object().unwrap().keys().map(|key| (key.clone(), all[key].clone())).collect::<serde_json::Map<_, _>>().into()
}

/// Whether `shown` has all `values`, a number in either notation.
fn holds(shown: &Value, values: &Value) -> bool {
    let same = |(key, want): (&String, &Value)| shown[key] == *want || shown[key].as_f64().is_some_and(|n| Some(n) == want.as_f64());
    values.as_object().unwrap().iter().all(same)
}

/// Whether the dialog opens with `values`; it is cancelled then.
#[track_caller]
fn assert_opens_with(app: &mut PhotocraftApp, command: &str, values: &Value, when: &str) {
    let ctx = app.ctx().clone();
    let id = open(app, command);
    let shown = fields(app, id, values);
    assert!(holds(&shown, values), "{command} {when}: {shown}, not {values}");
    crate::dialogs::cancel(app, &ctx, id).unwrap();
}

#[test]
fn the_dialog_opens_with_the_values_of_a_scripted_run() {
    for (command, confirmed, scripted) in filters() {
        let mut app = app();
        ok(&mut app, command, &confirmed);
        assert_opens_with(&mut app, command, &confirmed, "after OK");
        app.run(command, scripted.clone()).unwrap();
        assert_opens_with(&mut app, command, &scripted, "after a script");
        // A value that is left out keeps the remembered one.
        app.run(command, json!({})).unwrap();
        assert_opens_with(&mut app, command, &scripted, "after a script without values");
        ok(&mut app, command, &confirmed);
        assert_opens_with(&mut app, command, &confirmed, "after OK again");
    }
}

#[test]
fn a_run_in_the_background_counts_when_it_has_finished() {
    for (command, confirmed, scripted) in filters() {
        let mut app = app();
        ok(&mut app, command, &confirmed);
        app.background_jobs = true;
        app.run(command, scripted.clone()).unwrap();
        assert!(app.session.has_jobs(), "{command} runs in the background");
        let ctx = app.ctx().clone();
        // A test runner that is busy can take long, and its own time limit catches a job that never ends.
        while app.session.has_jobs() {
            crate::jobs_ui::tick(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_opens_with(&mut app, command, &scripted, "after a job");
    }
}

#[test]
fn a_played_action_counts_and_a_refused_run_or_a_cancelled_dialog_does_not() {
    for (command, confirmed, scripted) in filters() {
        let mut app = app();
        app.run("actions.record", json!({"name": "Bend"})).unwrap();
        app.run(command, scripted.clone()).unwrap();
        app.run("actions.stop", json!({})).unwrap();
        ok(&mut app, command, &confirmed);

        let ctx = app.ctx().clone();
        let id = open(&mut app, command);
        set(&mut app, id, &scripted);
        crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
        assert_opens_with(&mut app, command, &confirmed, "after Cancel");
        app.run("layer.setProps", json!({"locks": {"all": true}})).unwrap();
        assert!(app.run(command, scripted.clone()).is_err(), "{command} is refused on a locked layer");
        app.run("layer.setProps", json!({"locks": {"all": false}})).unwrap();
        assert_opens_with(&mut app, command, &confirmed, "after a refused run");

        let list = &app.session.actions().list;
        let bend = (0..64).find(|&i| list.action(i).is_some_and(|a| a.name == "Bend")).unwrap();
        crate::panels::actions::runner::play_targets(&mut app, &[bend], 0, 0).unwrap();
        assert_opens_with(&mut app, command, &scripted, "after an action");
    }
}

#[test]
fn a_smart_filter_shows_its_own_values() {
    for (command, confirmed, scripted) in filters() {
        let mut app = app();
        app.run(command, scripted.clone()).unwrap();
        let ctx = app.ctx().clone();
        let id = crate::filter_dialog::open_smart_edit(&mut app, command, confirmed.as_object().unwrap(), Value::Null).unwrap();
        let shown = fields(&app, id, &confirmed);
        assert!(holds(&shown, &confirmed), "{command}: {shown}, not {confirmed}");
        crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    }
}
