//! #27720: Crystallize without a cell size runs with the size of its last run, as in the reference application.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

const CRYSTALLIZE: &str = "filter.pixelate.crystallize";
const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 64, y1: 48 };

/// A layer on which cells of another size give other colours.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, y) in (0..48).flat_map(|y| (0..64).map(move |x| (x, y))) {
            surface.write_pixel(x, y, &[x as f32 / 63.0, y as f32 / 47.0, (x % 7) as f32 / 6.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// Runs `id` with `params` and a fixed seed for Crystallize, then undoes it: the size in the reply and the pixels.
fn run(s: &mut Session, id: &str, mut params: Value) -> (Option<f64>, Vec<f32>) {
    if id == CRYSTALLIZE {
        params["seed"] = json!(7);
    }
    let reply = s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(CANVAS);
    s.execute("edit.undo", json!({})).unwrap();
    (reply["filter"]["cellSize"].as_f64(), pixels)
}

#[test]
fn a_run_without_a_size_uses_the_last_one_and_10_before_any_run() {
    let mut s = session();
    assert_eq!(run(&mut s, CRYSTALLIZE, json!({})).0, Some(10.0), "no earlier run");
    let (_, at_25) = run(&mut s, CRYSTALLIZE, json!({"cellSize": 25}));
    assert_eq!(run(&mut s, CRYSTALLIZE, json!({})), (Some(25.0), at_25.clone()));
    assert_eq!(run(&mut s, "filter.lastFilter", json!({})), (Some(25.0), at_25), "Last Filter after the run without a size");
}

#[test]
fn another_filter_in_between_does_not_change_the_last_size() {
    let mut s = session();
    run(&mut s, CRYSTALLIZE, json!({"cellSize": 25}));
    run(&mut s, "filter.pixelate.mosaic", json!({"cellSize": 4}));
    assert_eq!(run(&mut s, CRYSTALLIZE, json!({})).0, Some(25.0));
    // The neighbours keep their own default.
    assert_eq!(run(&mut s, "filter.pixelate.mosaic", json!({})).0, Some(10.0));
    assert_eq!(run(&mut s, "filter.pixelate.pointillize", json!({})).0, Some(5.0));
}

#[test]
fn a_failed_run_is_not_remembered() {
    let mut s = session();
    run(&mut s, CRYSTALLIZE, json!({"cellSize": 25}));
    s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    s.execute(CRYSTALLIZE, json!({"cellSize": 40})).expect_err("the layer is locked");
    s.execute("layer.setProps", json!({"locks": {"pixels": false}})).unwrap();
    assert_eq!(run(&mut s, CRYSTALLIZE, json!({})).0, Some(25.0));
}

/// A step recorded from a run without a size holds the size that ran, so it plays back the same later.
#[test]
fn a_recorded_run_without_a_size_plays_back_at_the_size_it_had() {
    let mut s = session();
    run(&mut s, CRYSTALLIZE, json!({"cellSize": 25}));
    s.execute("actions.record", json!({"name": "Cells"})).unwrap();
    s.execute(CRYSTALLIZE, json!({"seed": 7})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    assert_eq!(s.actions().list.actions()[0].steps[0].params, json!({"seed": 7, "cellSize": 25}));
}

/// Also the first run of a session: the 10 it ran with counts as the last size.
#[test]
fn the_first_run_without_a_size_is_kept_at_10() {
    let mut s = session();
    s.execute(CRYSTALLIZE, json!({"seed": 7})).unwrap();
    assert_eq!(crate::filters::last_param(&s, CRYSTALLIZE, "cellSize"), Some(json!(10)));
}

#[test]
fn a_step_recorded_again_without_a_size_holds_the_size_that_ran() {
    let mut s = session();
    run(&mut s, CRYSTALLIZE, json!({"cellSize": 25}));
    s.actions_mut().list.push(Action::new("Cells", vec![ActionStep::new(CRYSTALLIZE, json!({"cellSize": 5}))])).unwrap();
    s.execute("actions.recordAgain", json!({"action": "Cells", "step": 0, "params": {"seed": 7}})).unwrap();
    assert_eq!(s.actions().list.actions()[0].steps[0].params, json!({"seed": 7, "cellSize": 25}));
}

/// Not measured, so it stays: a step that holds no size, from an older or an imported action, plays at 10.
#[test]
fn a_played_step_without_a_size_still_runs_at_10() {
    let mut s = session();
    let (_, at_10) = run(&mut s, CRYSTALLIZE, json!({"cellSize": 10}));
    run(&mut s, CRYSTALLIZE, json!({"cellSize": 25}));
    s.actions_mut().list.push(Action::new("Cells", vec![ActionStep::new(CRYSTALLIZE, json!({"seed": 7}))])).unwrap();
    assert_eq!(run(&mut s, "actions.play", json!({"action": "Cells"})).1, at_10);
}

/// A Conditional replaces the runs its branch made in the journal by its own entry; the size of the last of them is
/// still the last size, as after a Play, which keeps its runs there.
#[test]
fn a_size_used_inside_a_play_or_a_conditional_is_the_last_size() {
    let mut s = session();
    run(&mut s, CRYSTALLIZE, json!({"cellSize": 7}));
    s.actions_mut().list.push(Action::new("Cells", vec![ActionStep::new(CRYSTALLIZE, json!({"cellSize": 31}))])).unwrap();
    s.actions_mut().list.push(Action::new("Other", vec![ActionStep::new("filter.pixelate.mosaic", json!({"cellSize": 4}))])).unwrap();
    for (command, params) in [("actions.play", json!({"action": "Cells"})), ("actions.conditional", json!({"if": "always", "then": "Cells"}))] {
        run(&mut s, CRYSTALLIZE, json!({"cellSize": 7}));
        let from = s.journal.len();
        run(&mut s, command, params);
        if command == "actions.conditional" {
            // Its journal entry stands for the Crystallize it ran.
            assert!(s.journal[from..].iter().any(|(id, _)| id == command));
            assert!(!s.journal[from..].iter().any(|(id, _)| id == CRYSTALLIZE));
        }
        // Read, not run: a run of its own would be the last one from here on.
        assert_eq!(crate::filters::last_param(&s, CRYSTALLIZE, "cellSize"), Some(json!(31)), "{command}");
        // Another Play in between, without a Crystallize, does not forget it.
        run(&mut s, "actions.play", json!({"action": "Other"}));
        assert_eq!(run(&mut s, CRYSTALLIZE, json!({})).0, Some(31.0), "{command}, then another Play");
    }
}

/// Typing that is taken back or put back in another document moves the Conditional's entry in the journal.
#[test]
fn the_size_of_a_conditional_outlives_typing_steps_in_another_document() {
    let mut s = session();
    let title = s.execute("type.create", json!({"x": 5, "y": 40, "text": "Hi", "size": 20})).unwrap()["layer"].clone();
    // Not the entry of a new text, which its keystrokes would fold into.
    s.execute("layer.setProps", json!({"layer": title, "name": "Title"})).unwrap();
    // The first change opens the typing session, and a step takes back the second.
    for (at, typed) in [(2, "!"), (3, "?")] {
        s.execute("type.edit", json!({"layer": title, "replace": {"start": at, "end": at, "text": typed}, "coalesce": "type-1"})).unwrap();
    }
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    s.actions_mut().list.push(Action::new("Cells", vec![ActionStep::new(CRYSTALLIZE, json!({"cellSize": 31}))])).unwrap();
    s.actions_mut().list.push(Action::new("Other", vec![ActionStep::new("filter.pixelate.mosaic", json!({"cellSize": 4}))])).unwrap();
    s.execute(CRYSTALLIZE, json!({"cellSize": 7})).unwrap();
    s.execute("actions.conditional", json!({"if": "always", "then": "Cells"})).unwrap();
    for direction in ["back", "forward"] {
        assert!(s.set_active(0));
        let journal = s.journal.len();
        let reply = s.execute("type.editStep", json!({"session": "type-1", "direction": direction})).unwrap();
        assert_eq!(reply["stepped"], true, "{direction}");
        assert_ne!(s.journal.len(), journal, "{direction}: the change's own entry went out or came back");
        assert!(s.set_active(1));
        assert_eq!(crate::filters::last_param(&s, CRYSTALLIZE, "cellSize"), Some(json!(31)), "{direction}");
        // A Conditional that ran another filter does not forget it either.
        s.execute("actions.conditional", json!({"if": "always", "then": "Other"})).unwrap();
        assert_eq!(crate::filters::last_param(&s, CRYSTALLIZE, "cellSize"), Some(json!(31)), "{direction}, then another filter");
    }
}
