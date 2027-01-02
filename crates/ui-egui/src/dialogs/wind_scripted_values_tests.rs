//! #32465: Wind run without some of its settings takes them from its last run, as in the reference application. The
//! dialog follows such runs too (`dialog`).

use photocraft_engine::Session;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::{Value, json};

const WIND: &str = "filter.stylize.wind";

/// A layer of clouds, on which every method and direction gives other pixels.
fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("filter.render.clouds", json!({"seed": 3})).unwrap();
    s
}

/// Runs `id` with `params` (Wind with seed 7 unless they name one), then undoes it: the reply's filter and the pixels.
fn run(s: &mut Session, id: &str, mut params: Value) -> (Value, Vec<f32>) {
    if id == WIND && params.get("seed").is_none() {
        params["seed"] = json!(7);
    }
    let reply = s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds());
    s.execute("edit.undo", json!({})).unwrap();
    (reply["filter"].clone(), pixels)
}

fn settings(filter: &Value) -> (Value, Value) {
    (filter["method"].clone(), filter["fromRight"].clone())
}

#[test]
fn a_run_without_settings_uses_the_last_ones_and_wind_from_the_right_before_any() {
    let mut s = session();
    assert_eq!(settings(&run(&mut s, WIND, json!({})).0), (json!("wind"), json!(true)), "no earlier run");
    let (_, stagger_left) = run(&mut s, WIND, json!({"method": "stagger", "direction": "fromLeft"}));
    let (filter, pixels) = run(&mut s, WIND, json!({}));
    assert_eq!(settings(&filter), (json!("stagger"), json!(false)));
    assert!(pixels == stagger_left, "the run without settings draws as the last one");
    // A method alone keeps the stored direction.
    assert_eq!(settings(&run(&mut s, WIND, json!({"method": "blast"})).0), (json!("blast"), json!(false)));
    assert_eq!(settings(&run(&mut s, "filter.lastFilter", json!({})).0), (json!("blast"), json!(false)), "Last Filter");
    // Neither the seed of a run nor another filter in between changes what comes next.
    s.execute(WIND, json!({"method": "stagger", "direction": "fromLeft", "seed": 9})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(run(&mut s, "filter.stylize.tiles", json!({"seed": 1})).0["count"], json!(10), "Tiles keeps its own default");
    let reply = s.execute(WIND, json!({})).unwrap();
    assert_eq!(settings(&reply["filter"]), (json!("stagger"), json!(false)));
    assert!(reply["filter"]["seed"].as_u64().is_some_and(|seed| ![0, 9].contains(&seed)), "a new seed (#32459): {reply}");
}

#[test]
fn a_refused_run_changes_nothing_and_a_played_step_without_settings_keeps_the_defaults() {
    let mut s = session();
    run(&mut s, WIND, json!({"method": "stagger", "direction": "fromLeft"}));
    s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    s.execute(WIND, json!({"method": "blast", "direction": "fromRight"})).expect_err("the layer is locked");
    s.execute("layer.setProps", json!({"locks": {"pixels": false}})).unwrap();
    assert_eq!(settings(&run(&mut s, WIND, json!({})).0), (json!("stagger"), json!(false)));
    // Not measured, so it stays: a step that holds no settings plays as Wind from the right.
    let (_, defaults) = run(&mut s, WIND, json!({"method": "wind", "direction": "fromRight"}));
    run(&mut s, WIND, json!({"method": "stagger", "direction": "fromLeft"}));
    s.actions_mut().list.push(Action::new("Gust", vec![ActionStep::new(WIND, json!({"seed": 7}))])).unwrap();
    assert!(run(&mut s, "actions.play", json!({"action": "Gust"})).1 == defaults);
}

/// #32465: the Wind dialog opens with the values of the last run, also of one from a script or a background job.
/// Cancel and a refused run change nothing, and OK sets what a run without values uses.
mod dialog {
    use craft::ui::patterns::form_dialogs::HostedParamDialog;
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    use serde_json::{Value, json};

    use crate::PhotocraftApp;

    const COMMAND: &str = "filter.stylize.wind";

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
        assert_opens_with(&mut app, &json!({"method": "wind", "direction": "fromRight"}), "at the first opening");
        let before = shown(&mut app);
        app.run(COMMAND, json!({"method": "stagger", "direction": "fromLeft", "seed": 37})).unwrap();
        assert_opens_with(&mut app, &json!({"method": "stagger", "direction": "fromLeft"}), "after a script");
        // The seed of the run is not remembered.
        let after = shown(&mut app);
        assert_eq!(after["seed"], before["seed"], "the seed is not remembered");
        run_in_background(&mut app, json!({"method": "blast", "direction": "fromRight"}));
        assert_opens_with(&mut app, &json!({"method": "blast", "direction": "fromRight"}), "after a background job");
        // A played action counts too.
        app.session
            .actions_mut()
            .list
            .push(Action::new("Step", vec![ActionStep::new(COMMAND, json!({"method": "stagger", "direction": "fromLeft"}))]))
            .unwrap();
        app.run("actions.play", json!({"action": "Step"})).unwrap();
        assert_opens_with(&mut app, &json!({"method": "stagger", "direction": "fromLeft"}), "after a played action");
    }

    #[test]
    fn cancel_and_a_refused_run_change_nothing_and_ok_sets_what_a_run_without_values_uses() {
        let mut app = app();
        close_with(&mut app, &json!({"method": "blast", "direction": "fromLeft"}), true);
        let reply = app.run(COMMAND, json!({"seed": 1})).unwrap();
        assert!(ran_with(&reply, &json!({"method": "blast", "fromRight": false})), "a run without values after OK: {reply}");
        close_with(&mut app, &json!({"method": "stagger", "direction": "fromRight"}), false);
        assert_opens_with(&mut app, &json!({"method": "blast", "direction": "fromLeft"}), "after Cancel");
        let reply = app.run(COMMAND, json!({"seed": 1})).unwrap();
        assert!(ran_with(&reply, &json!({"method": "blast", "fromRight": false})), "a run without values after Cancel: {reply}");
        app.run("layer.setProps", json!({"locks": {"all": true}})).unwrap();
        assert!(app.run(COMMAND, json!({"method": "stagger", "direction": "fromRight"})).is_err(), "a locked layer refuses the run");
        app.run("layer.setProps", json!({"locks": {"all": false}})).unwrap();
        assert_opens_with(&mut app, &json!({"method": "blast", "direction": "fromLeft"}), "after a refused run");
    }
}
