//! #32176: Tiles run without some of its settings takes them from its last run, as in the reference application. The
//! dialog follows such runs too (`dialog`).

use photocraft_engine::Session;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::{Value, json};

const TILES: &str = "filter.stylize.tiles";

/// A layer of clouds, on which other tiles give other pixels.
fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("filter.render.clouds", json!({"seed": 3})).unwrap();
    s
}

/// Runs `id` with `params` (Tiles with seed 7 unless they name one), then undoes it: the reply's filter and the pixels.
fn run(s: &mut Session, id: &str, mut params: Value) -> (Value, Vec<f32>) {
    if id == TILES && params.get("seed").is_none() {
        params["seed"] = json!(7);
    }
    let reply = s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds());
    s.execute("edit.undo", json!({})).unwrap();
    (reply["filter"].clone(), pixels)
}

fn settings(filter: &Value) -> (Value, Value, Value) {
    (filter["count"].clone(), filter["maxOffset"].clone(), filter["fill"].clone())
}

#[test]
fn a_run_without_settings_uses_the_last_ones_and_10_10_background_before_any() {
    let mut s = session();
    let (first, _) = run(&mut s, TILES, json!({}));
    assert_eq!(settings(&first), (json!(10), json!(10.0), json!("background")), "no earlier run");
    let (_, scripted) = run(&mut s, TILES, json!({"count": 20, "maxOffset": 50, "fill": "inverse"}));
    let (filter, pixels) = run(&mut s, TILES, json!({}));
    assert_eq!(settings(&filter), (json!(20), json!(50.0), json!("inverse")));
    assert!(pixels == scripted, "the run without settings draws as the last one");
    // Some values alone take the others from the last run.
    assert_eq!(settings(&run(&mut s, TILES, json!({"count": 5})).0), (json!(5), json!(50.0), json!("inverse")));
    assert_eq!(settings(&run(&mut s, "filter.lastFilter", json!({})).0), (json!(5), json!(50.0), json!("inverse")), "Last Filter");
    // The colours and the seed of a run are not remembered: the next run takes the current colours.
    let red_green = json!({"count": 5, "foreground": [1.0, 0.0, 0.0], "background": [0.0, 1.0, 0.0], "seed": 9});
    s.execute(TILES, red_green).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    // Another filter in between keeps its own default and does not change Tiles' last values.
    assert_eq!(run(&mut s, "filter.stylize.wind", json!({"seed": 1})).0["method"], json!("wind"), "Wind keeps its own default");
    let reply = s.execute(TILES, json!({})).unwrap();
    let filter = &reply["filter"];
    assert_eq!(settings(filter), (json!(5), json!(50.0), json!("inverse")));
    assert_eq!((&filter["foreground"], &filter["background"]), (&first["foreground"], &first["background"]));
    assert!(filter["seed"].as_u64().is_some_and(|seed| ![0, 9].contains(&seed)), "a new seed (#32167): {filter}");
}

#[test]
fn a_refused_run_changes_nothing_and_a_played_step_without_settings_keeps_the_defaults() {
    let mut s = session();
    run(&mut s, TILES, json!({"count": 20, "maxOffset": 50, "fill": "inverse"}));
    s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    s.execute(TILES, json!({"count": 3, "maxOffset": 3, "fill": "unaltered"})).expect_err("the layer is locked");
    s.execute("layer.setProps", json!({"locks": {"pixels": false}})).unwrap();
    assert_eq!(settings(&run(&mut s, TILES, json!({})).0), (json!(20), json!(50.0), json!("inverse")));
    // Not measured, so it stays: a step that holds no settings plays with 10, 10 and the background colour.
    let (_, defaults) = run(&mut s, TILES, json!({"count": 10, "maxOffset": 10, "fill": "background"}));
    run(&mut s, TILES, json!({"count": 20, "maxOffset": 50, "fill": "inverse"}));
    s.actions_mut().list.push(Action::new("Tile", vec![ActionStep::new(TILES, json!({"seed": 7}))])).unwrap();
    assert!(run(&mut s, "actions.play", json!({"action": "Tile"})).1 == defaults);
}

/// #32176: the Tiles dialog opens with the values of the last run, also of one from a script or a background job.
/// Cancel and a refused run change nothing, and OK sets what a run without values uses.
mod dialog {
    use craft::ui::patterns::form_dialogs::HostedParamDialog;
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    use serde_json::{Value, json};

    use crate::PhotocraftApp;

    fn coloured() -> Value {
        json!({"count": 20, "foreground": [1.0, 0.0, 0.0], "background": [0.0, 1.0, 0.0]})
    }

    const COMMAND: &str = "filter.stylize.tiles";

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
        assert_opens_with(&mut app, &json!({"count": 10, "maxOffset": 10, "fill": "background"}), "at the first opening");
        let before = shown(&mut app);
        app.run(COMMAND, json!({"count": 20, "maxOffset": 50, "fill": "inverse", "seed": 37, "foreground": [1.0, 0.0, 0.0], "background": [0.0, 1.0, 0.0]}))
            .unwrap();
        assert_opens_with(&mut app, &json!({"count": 20, "maxOffset": 50, "fill": "inverse"}), "after a script");
        // Neither the seed nor the two colours of the run are remembered.
        let after = shown(&mut app);
        for key in ["seed", "foreground", "background"] {
            assert_eq!(after[key], before[key], "{key} is not remembered");
        }
        run_in_background(&mut app, json!({"count": 30, "maxOffset": 20, "fill": "unaltered"}));
        assert_opens_with(&mut app, &json!({"count": 30, "maxOffset": 20, "fill": "unaltered"}), "after a background job");
        // A played action counts too.
        app.session
            .actions_mut()
            .list
            .push(Action::new("Step", vec![ActionStep::new(COMMAND, json!({"count": 20, "maxOffset": 50, "fill": "inverse"}))]))
            .unwrap();
        app.run("actions.play", json!({"action": "Step"})).unwrap();
        assert_opens_with(&mut app, &json!({"count": 20, "maxOffset": 50, "fill": "inverse"}), "after a played action");
    }

    #[test]
    fn cancel_and_a_refused_run_change_nothing_and_ok_sets_what_a_run_without_values_uses() {
        let mut app = app();
        close_with(&mut app, &json!({"count": 4, "maxOffset": 30, "fill": "foreground"}), true);
        let reply = app.run(COMMAND, json!({"seed": 1})).unwrap();
        assert!(ran_with(&reply, &json!({"count": 4, "maxOffset": 30, "fill": "foreground"})), "a run without values after OK: {reply}");
        close_with(&mut app, &json!({"count": 40, "maxOffset": 40, "fill": "inverse"}), false);
        assert_opens_with(&mut app, &json!({"count": 4, "maxOffset": 30, "fill": "foreground"}), "after Cancel");
        let reply = app.run(COMMAND, json!({"seed": 1})).unwrap();
        assert!(ran_with(&reply, &json!({"count": 4, "maxOffset": 30, "fill": "foreground"})), "a run without values after Cancel: {reply}");
        app.run("layer.setProps", json!({"locks": {"all": true}})).unwrap();
        assert!(app.run(COMMAND, json!({"count": 40, "maxOffset": 40, "fill": "inverse"})).is_err(), "a locked layer refuses the run");
        app.run("layer.setProps", json!({"locks": {"all": false}})).unwrap();
        assert_opens_with(&mut app, &json!({"count": 4, "maxOffset": 30, "fill": "foreground"}), "after a refused run");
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
