//! #29822: the Extrude dialog opens with the values of the last run, also of one from a script or an action.

/// #29822: the Extrude dialog opens with the values of the last run, also of one from a script or a background job.
/// Cancel and a refused run change nothing, and OK sets what a run without values uses.
mod dialog {
    use craft::ui::patterns::form_dialogs::HostedParamDialog;
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    use serde_json::{Value, json};

    use crate::PhotocraftApp;

    const COMMAND: &str = "filter.stylize.extrude";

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
        assert_opens_with(
            &mut app,
            &json!({"type": "blocks", "size": 30, "depth": 30, "depthMode": "random", "solidFrontFaces": false, "maskIncompleteBlocks": false}),
            "at the first opening",
        );
        let before = shown(&mut app);
        app.run(
            COMMAND,
            json!({"type": "pyramids", "size": 16, "depth": 20, "depthMode": "levelBased", "solidFrontFaces": false, "maskIncompleteBlocks": true, "seed": 37}),
        )
        .unwrap();
        assert_opens_with(
            &mut app,
            &json!({"type": "pyramids", "size": 16, "depth": 20, "depthMode": "levelBased", "solidFrontFaces": false, "maskIncompleteBlocks": true}),
            "after a script",
        );
        // The seed of the run is not remembered.
        let after = shown(&mut app);
        assert_eq!(after["seed"], before["seed"], "the seed is not remembered");
        run_in_background(
            &mut app,
            json!({"type": "blocks", "size": 12, "depth": 40, "depthMode": "random", "solidFrontFaces": true, "maskIncompleteBlocks": false}),
        );
        assert_opens_with(
            &mut app,
            &json!({"type": "blocks", "size": 12, "depth": 40, "depthMode": "random", "solidFrontFaces": true, "maskIncompleteBlocks": false}),
            "after a background job",
        );
        // A played action counts too.
        app.session
            .actions_mut()
            .list
            .push(Action::new(
                "Step",
                vec![ActionStep::new(
                    COMMAND,
                    json!({"type": "pyramids", "size": 16, "depth": 20, "depthMode": "levelBased", "solidFrontFaces": false, "maskIncompleteBlocks": true}),
                )],
            ))
            .unwrap();
        app.run("actions.play", json!({"action": "Step"})).unwrap();
        assert_opens_with(
            &mut app,
            &json!({"type": "pyramids", "size": 16, "depth": 20, "depthMode": "levelBased", "solidFrontFaces": false, "maskIncompleteBlocks": true}),
            "after a played action",
        );
    }

    #[test]
    fn cancel_and_a_refused_run_change_nothing_and_ok_sets_what_a_run_without_values_uses() {
        let mut app = app();
        close_with(
            &mut app,
            &json!({"type": "pyramids", "size": 24, "depth": 10, "depthMode": "levelBased", "solidFrontFaces": true, "maskIncompleteBlocks": true}),
            true,
        );
        let reply = app.run(COMMAND, json!({"seed": 1})).unwrap();
        assert!(
            ran_with(&reply, &json!({"kind": "pyramids", "size": 24, "depth": 10, "levelBased": true, "solidFront": true, "maskIncomplete": true})),
            "a run without values after OK: {reply}"
        );
        close_with(
            &mut app,
            &json!({"type": "blocks", "size": 50, "depth": 50, "depthMode": "random", "solidFrontFaces": false, "maskIncompleteBlocks": false}),
            false,
        );
        assert_opens_with(
            &mut app,
            &json!({"type": "pyramids", "size": 24, "depth": 10, "depthMode": "levelBased", "solidFrontFaces": true, "maskIncompleteBlocks": true}),
            "after Cancel",
        );
        let reply = app.run(COMMAND, json!({"seed": 1})).unwrap();
        assert!(
            ran_with(&reply, &json!({"kind": "pyramids", "size": 24, "depth": 10, "levelBased": true, "solidFront": true, "maskIncomplete": true})),
            "a run without values after Cancel: {reply}"
        );
        app.run("layer.setProps", json!({"locks": {"all": true}})).unwrap();
        assert!(app.run(COMMAND, json!({"type": "blocks", "size": 50, "depth": 50})).is_err(), "a locked layer refuses the run");
        app.run("layer.setProps", json!({"locks": {"all": false}})).unwrap();
        assert_opens_with(
            &mut app,
            &json!({"type": "pyramids", "size": 24, "depth": 10, "depthMode": "levelBased", "solidFrontFaces": true, "maskIncompleteBlocks": true}),
            "after a refused run",
        );
    }

    #[test]
    fn a_size_or_depth_a_script_passed_outside_the_range_is_remembered_as_the_one_that_ran() {
        let mut app = app();
        app.run(COMMAND, json!({"size": 1000, "depth": 0})).unwrap();
        assert_opens_with(&mut app, &json!({"size": 255, "depth": 1}), "after a script with values outside the range");
        app.run(COMMAND, json!({"size": 1, "depth": 900})).unwrap();
        assert_opens_with(&mut app, &json!({"size": 2, "depth": 255}), "after a script with the other ends");
    }

    /// OK in the desktop app only starts the job: a job that is cancelled changes neither what the dialog opens with nor
    /// what a run without values uses, and one that lands changes both.
    #[test]
    fn a_dialog_run_in_the_background_is_remembered_when_it_lands_and_not_when_it_is_cancelled() {
        for cancelled in [true, false] {
            let mut app = app();
            app.run(COMMAND, json!({"size": 16, "depth": 20})).unwrap();
            app.background_jobs = true;
            let (ctx, id) = (app.ctx().clone(), crate::filter_dialog::open(&mut app, COMMAND).expect("the dialog opens"));
            for (key, value) in [("size", json!(40)), ("depth", json!(50)), ("type", json!("pyramids"))] {
                app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
            }
            crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
            assert!(app.session.has_jobs(), "OK started a job");
            if cancelled {
                app.session.cancel_all_jobs();
            }
            while app.session.has_jobs() {
                crate::jobs_ui::tick(&mut app, &ctx);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            crate::jobs_ui::tick(&mut app, &ctx);
            app.background_jobs = false;
            let want = if cancelled { json!({"type": "blocks", "size": 16, "depth": 20}) } else { json!({"type": "pyramids", "size": 40, "depth": 50}) };
            assert_opens_with(&mut app, &want, &format!("the dialog, cancelled: {cancelled}"));
            let reply = app.run(COMMAND, json!({})).unwrap();
            let ran = if cancelled { json!({"kind": "blocks", "size": 16, "depth": 20}) } else { json!({"kind": "pyramids", "size": 40, "depth": 50}) };
            assert!(ran_with(&reply, &ran), "a run without values, cancelled: {cancelled}: {reply}");
        }
    }
}
