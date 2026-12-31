//! #30880: Mezzotint run without a type uses the type of its last run, as in the reference application. The dialog
//! follows such runs too (`dialog`).

use photocraft_engine::Session;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::{Value, json};

const MEZZOTINT: &str = "filter.pixelate.mezzotint";

/// A layer of clouds, on which every type gives other pixels.
fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("filter.render.clouds", json!({"seed": 3})).unwrap();
    s
}

/// Runs `id` with `params` (Mezzotint with seed 7 unless they name one), then undoes it: the reply's filter and the
/// pixels.
fn run(s: &mut Session, id: &str, mut params: Value) -> (Value, Vec<f32>) {
    if id == MEZZOTINT && params.get("seed").is_none() {
        params["seed"] = json!(7);
    }
    let reply = s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds());
    s.execute("edit.undo", json!({})).unwrap();
    (reply["filter"].clone(), pixels)
}

#[test]
fn a_run_without_a_type_uses_the_last_one_and_fine_dots_before_any() {
    let mut s = session();
    assert_eq!(run(&mut s, MEZZOTINT, json!({})).0["kind"], json!("fineDots"), "nothing used yet");
    // As after OK with Medium Lines: the dialog runs the filter with its type.
    let (_, medium_lines) = run(&mut s, MEZZOTINT, json!({"type": "mediumLines"}));
    let (filter, pixels) = run(&mut s, MEZZOTINT, json!({}));
    assert_eq!(filter["kind"], json!("mediumLines"));
    assert!(pixels == medium_lines, "the run without a type draws as the last one");
    run(&mut s, MEZZOTINT, json!({"type": "coarseDots"}));
    assert_eq!(run(&mut s, MEZZOTINT, json!({})).0["kind"], json!("coarseDots"));
    // The seed is not remembered, and another filter in between keeps its own default.
    s.execute(MEZZOTINT, json!({"type": "longStrokes", "seed": 9})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(run(&mut s, "filter.pixelate.pointillize", json!({"seed": 1})).0["cellSize"], json!(5.0), "Pointillize keeps its own default");
    let reply = s.execute(MEZZOTINT, json!({})).unwrap();
    assert_eq!(reply["filter"]["kind"], json!("longStrokes"));
    assert!(reply["filter"]["seed"].as_u64().is_some_and(|seed| seed != 0 && seed != 9), "the run draws a seed of its own (#30872): {reply}");
}

#[test]
fn a_failed_run_stores_nothing_and_a_played_step_without_a_type_keeps_fine_dots() {
    let mut s = session();
    run(&mut s, MEZZOTINT, json!({"type": "coarseDots"}));
    s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    s.execute(MEZZOTINT, json!({"type": "longLines"})).expect_err("the layer is locked");
    s.execute("layer.setProps", json!({"locks": {"pixels": false}})).unwrap();
    assert_eq!(run(&mut s, MEZZOTINT, json!({})).0["kind"], json!("coarseDots"));
    // Not measured, so it stays: a step that holds no type plays as Fine Dots.
    let (_, fine_dots) = run(&mut s, MEZZOTINT, json!({"type": "fineDots"}));
    run(&mut s, MEZZOTINT, json!({"type": "coarseDots"}));
    s.actions_mut().list.push(Action::new("Dots", vec![ActionStep::new(MEZZOTINT, json!({"seed": 7}))])).unwrap();
    assert!(run(&mut s, "actions.play", json!({"action": "Dots"})).1 == fine_dots);
}

/// #30880: the Mezzotint dialog opens with the values of the last run, also of one from a script or a background job.
/// Cancel and a refused run change nothing, and OK sets what a run without values uses.
mod dialog {
    use craft::ui::patterns::form_dialogs::HostedParamDialog;
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    use serde_json::{Value, json};

    use crate::PhotocraftApp;

    const COMMAND: &str = "filter.pixelate.mezzotint";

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
        assert_opens_with(&mut app, &json!({"type": "fineDots"}), "at the first opening");
        let before = shown(&mut app);
        app.run(COMMAND, json!({"type": "longStrokes", "seed": 37})).unwrap();
        assert_opens_with(&mut app, &json!({"type": "longStrokes"}), "after a script");
        // The seed of the run is not remembered.
        let after = shown(&mut app);
        assert_eq!(after["seed"], before["seed"], "the seed is not remembered");
        run_in_background(&mut app, json!({"type": "coarseDots"}));
        assert_opens_with(&mut app, &json!({"type": "coarseDots"}), "after a background job");
        // A played action counts too.
        app.session.actions_mut().list.push(Action::new("Step", vec![ActionStep::new(COMMAND, json!({"type": "longStrokes"}))])).unwrap();
        app.run("actions.play", json!({"action": "Step"})).unwrap();
        assert_opens_with(&mut app, &json!({"type": "longStrokes"}), "after a played action");
    }

    #[test]
    fn cancel_and_a_refused_run_change_nothing_and_ok_sets_what_a_run_without_values_uses() {
        let mut app = app();
        close_with(&mut app, &json!({"type": "mediumLines"}), true);
        let reply = app.run(COMMAND, json!({"seed": 1})).unwrap();
        assert!(ran_with(&reply, &json!({"kind": "mediumLines"})), "a run without values after OK: {reply}");
        close_with(&mut app, &json!({"type": "shortLines"}), false);
        assert_opens_with(&mut app, &json!({"type": "mediumLines"}), "after Cancel");
        let reply = app.run(COMMAND, json!({"seed": 1})).unwrap();
        assert!(ran_with(&reply, &json!({"kind": "mediumLines"})), "a run without values after Cancel: {reply}");
        app.run("layer.setProps", json!({"locks": {"all": true}})).unwrap();
        assert!(app.run(COMMAND, json!({"type": "shortLines"})).is_err(), "a locked layer refuses the run");
        app.run("layer.setProps", json!({"locks": {"all": false}})).unwrap();
        assert_opens_with(&mut app, &json!({"type": "mediumLines"}), "after a refused run");
    }
}
