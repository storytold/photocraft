//! #31661: the Pointillize dialog opens with the cell size of the last run, also of one from a script or an action.

/// #31661: the Pointillize dialog opens with the values of the last run, also of one from a script or a background job.
/// Cancel and a refused run change nothing, and OK sets what a run without values uses.
mod dialog {
    use craft::ui::patterns::form_dialogs::HostedParamDialog;
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    use serde_json::{Value, json};

    use crate::PhotocraftApp;

    fn coloured() -> Value {
        json!({"cellSize": 7, "background": [1.0, 0.0, 0.0]})
    }

    const COMMAND: &str = "filter.pixelate.pointillize";

    fn app() -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 48, "background": "transparent"})).unwrap();
        app.run("edit.fill", json!({"color": "#808080"})).unwrap();
        app
    }

    /// Opens the dialog, sets `values` in it and presses OK, or Cancel when `confirm` is false.
    fn close_with(app: &mut PhotocraftApp, values: &Value, confirm: bool) {
        let ctx = app.ctx().clone();
        let id = crate::filter_dialog::open(app, COMMAND).expect("the dialog opens");
        for (key, value) in values.as_object().unwrap() {
            app.framework.dialogs.set_json_field(&ctx, id, key, value.clone()).unwrap();
        }
        if confirm {
            crate::dialogs::confirm(app, &ctx, id).unwrap();
        } else {
            crate::dialogs::cancel(app, &ctx, id).unwrap();
        }
    }

    /// All fields of a freshly opened dialog; it is cancelled then.
    fn shown(app: &mut PhotocraftApp) -> Value {
        let ctx = app.ctx().clone();
        let id = crate::filter_dialog::open(app, COMMAND).expect("the dialog opens");
        let all = serde_json::to_value(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields()).unwrap();
        crate::dialogs::cancel(app, &ctx, id).unwrap();
        all
    }

    /// Whether `shown` has all `want`, a number in either notation.
    fn holds(shown: &Value, want: &Value) -> bool {
        want.as_object().unwrap().iter().all(|(key, want)| shown[key] == *want || shown[key].as_f64().is_some_and(|n| Some(n) == want.as_f64()))
    }

    #[track_caller]
    fn assert_opens_with(app: &mut PhotocraftApp, want: &Value, when: &str) {
        let got = shown(app);
        assert!(holds(&got, want), "{COMMAND} {when}: {got}, not {want}");
    }

    /// Runs `params` as a background job and steps frames until it has landed.
    fn run_in_background(app: &mut PhotocraftApp, params: Value) {
        app.background_jobs = true;
        app.run(COMMAND, params).unwrap();
        assert!(app.session.has_jobs(), "the filter runs in the background");
        let ctx = app.ctx().clone();
        // A busy test runner can take long, and the test's own time limit catches a job that never ends.
        while app.session.has_jobs() {
            crate::jobs_ui::tick(app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        crate::jobs_ui::tick(app, &ctx);
        app.background_jobs = false;
    }

    /// Whether the reply's filter holds all `want`, a number in either notation.
    fn ran_with(reply: &Value, want: &Value) -> bool {
        holds(&reply["filter"], want)
    }

    #[test]
    fn the_dialog_opens_with_the_values_of_a_scripted_run_also_one_in_the_background() {
        let mut app = app();
        assert_opens_with(&mut app, &json!({"cellSize": 5}), "at the first opening");
        let before = shown(&mut app);
        app.run(COMMAND, json!({"cellSize": 7, "seed": 37, "background": [1.0, 0.0, 0.0]})).unwrap();
        assert_opens_with(&mut app, &json!({"cellSize": 7}), "after a script");
        // Neither the seed nor the background colour of the run is remembered.
        let after = shown(&mut app);
        for key in ["seed", "background"] {
            assert_eq!(after[key], before[key], "{key} is not remembered");
        }
        run_in_background(&mut app, json!({"cellSize": 25}));
        assert_opens_with(&mut app, &json!({"cellSize": 25}), "after a background job");
        // A played action counts too.
        app.session.actions_mut().list.push(Action::new("Step", vec![ActionStep::new(COMMAND, json!({"cellSize": 7}))])).unwrap();
        app.run("actions.play", json!({"action": "Step"})).unwrap();
        assert_opens_with(&mut app, &json!({"cellSize": 7}), "after a played action");
    }

    #[test]
    fn cancel_and_a_refused_run_change_nothing_and_ok_sets_what_a_run_without_values_uses() {
        let mut app = app();
        close_with(&mut app, &json!({"cellSize": 12}), true);
        let reply = app.run(COMMAND, json!({"seed": 1})).unwrap();
        assert!(ran_with(&reply, &json!({"cellSize": 12})), "a run without values after OK: {reply}");
        close_with(&mut app, &json!({"cellSize": 40}), false);
        assert_opens_with(&mut app, &json!({"cellSize": 12}), "after Cancel");
        let reply = app.run(COMMAND, json!({"seed": 1})).unwrap();
        assert!(ran_with(&reply, &json!({"cellSize": 12})), "a run without values after Cancel: {reply}");
        app.run("layer.setProps", json!({"locks": {"all": true}})).unwrap();
        assert!(app.run(COMMAND, json!({"cellSize": 40})).is_err(), "a locked layer refuses the run");
        app.run("layer.setProps", json!({"locks": {"all": false}})).unwrap();
        assert_opens_with(&mut app, &json!({"cellSize": 12}), "after a refused run");
    }

    /// A Conditional replaces its branch's runs in the journal by its own entry; the dialog still follows the run.
    #[test]
    fn a_run_inside_a_conditional_is_what_the_dialog_opens_with() {
        let mut app = app();
        close_with(&mut app, &json!({"cellSize": 12}), true);
        app.session.actions_mut().list.push(Action::new("Dots", vec![ActionStep::new(COMMAND, json!({"cellSize": 25, "seed": 1}))])).unwrap();
        app.background_jobs = false;
        let from = app.session.journal.len();
        app.session.execute("actions.conditional", json!({"if": "always", "then": "Dots"})).unwrap();
        assert!(!app.session.journal[from..].iter().any(|(id, _)| id == COMMAND), "the branch's run is not in the journal");
        crate::filter_dialog::remember_runs(&mut app, from);
        assert_opens_with(&mut app, &json!({"cellSize": 25}), "after a Conditional");
    }

    /// A dialog OK after a scripted run with other colours runs with the current colours, not the script's.
    #[test]
    fn ok_after_a_scripted_run_with_colours_does_not_take_them() {
        let mut app = app();
        app.run(COMMAND, coloured()).unwrap();
        close_with(&mut app, &json!({}), true);
        let (id, params) = app.session.journal.last().cloned().unwrap();
        assert_eq!(id, COMMAND);
        for key in ["foreground", "background"] {
            assert!(params.get(key).is_none_or(|v| coloured().get(key) != Some(v)), "{key}: {params}");
        }
    }
}
