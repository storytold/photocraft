//! #31941: After an Undo the Brush's ⇧-click line starts at the end of the last stroke still in effect, and with no
//! stroke left the ⇧-click paints one dab. #33985: the same for the History Brush.

use craft::automation::actions::ActionStep;
use egui::{Key, Modifiers};
use photocraft_engine::actions_cmds::{Action, ActionsExt};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const FIRST: [f64; 2] = [100.5, 100.5];
const SECOND: [f64; 2] = [300.5, 100.5];
const THIRD: [f64; 2] = [500.5, 100.5];
const END: [f64; 2] = [100.5, 300.5];

fn document(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    pick(&mut app, tool);
    app.sync_views();
    testing::shown(&mut app);
    let scale = app.canvas_ppp();
    let view = &mut app.ui.views[0];
    view.zoom = scale;
    view.clear_pending();
    testing::shown(&mut app);
    app
}

/// Picks `tool`, with a hard 21 px tip.
fn pick(app: &mut PhotocraftApp, tool: Tool) {
    crate::tool_memory::select(app, tool);
    app.run("tools.setBrush", json!({"brush": {"size": 21, "hardness": 1.0}})).unwrap();
    app.session.tools.brush.smoothing.amount = 0.0;
}

/// Whether the topmost layer is painted halfway between `from` and `END`.
fn line_from(app: &PhotocraftApp, from: [f64; 2]) -> bool {
    let [x, y] = [0, 1].map(|i| ((from[i] + END[i]) / 2.0) as i32);
    app.session.active().unwrap().doc.layers.last().unwrap().surface().unwrap().rgba(x, y)[3] > 0.5
}

fn undo(app: &mut PhotocraftApp) {
    let before = app.session.active().unwrap().history.current_id();
    testing::key(app, Key::Z, Modifiers::COMMAND);
    assert_ne!(app.session.active().unwrap().history.current_id(), before, "the key undid a step");
}

/// Clicks with the Brush at each of `clicks`, does `between`, ⇧-clicks at `END`: the clicks a line joins to it.
fn joined(clicks: &[[f64; 2]], between: impl FnOnce(&mut PhotocraftApp)) -> Vec<[f64; 2]> {
    joined_with(Tool::Brush, clicks, between)
}

fn joined_with(tool: Tool, clicks: &[[f64; 2]], between: impl FnOnce(&mut PhotocraftApp)) -> Vec<[f64; 2]> {
    let mut app = document(tool);
    for at in clicks {
        testing::click(&mut app, *at, Modifiers::NONE);
    }
    between(&mut app);
    let before = app.session.active().unwrap().revision;
    testing::click(&mut app, END, Modifiers::SHIFT);
    assert_ne!(app.session.active().unwrap().revision, before, "the ⇧-click paints");
    clicks.iter().copied().filter(|at| line_from(&app, *at)).collect()
}

#[test]
fn after_an_undo_the_line_starts_at_the_last_stroke_left() {
    assert_eq!(joined(&[FIRST, SECOND], undo), [FIRST], "one of two undone");
    let twice = |app: &mut PhotocraftApp| {
        undo(app);
        undo(app);
    };
    assert_eq!(joined(&[FIRST, SECOND, THIRD], twice), [FIRST], "two of three undone");
    let other_step = |app: &mut PhotocraftApp| {
        undo(app);
        app.run("select.all", json!({})).unwrap();
    };
    assert_eq!(joined(&[FIRST, SECOND], other_step), [FIRST], "another step in place of the undone stroke");
    let non_linear = |app: &mut PhotocraftApp| {
        app.session.active_mut().unwrap().history.non_linear = true;
        other_step(app);
    };
    assert_eq!(joined(&[FIRST, SECOND], non_linear), [FIRST], "the undone stroke is still listed as an earlier state");
}

#[test]
fn with_no_stroke_left_the_shift_click_paints_one_dab() {
    assert!(joined(&[SECOND], undo).is_empty());
}

#[test]
fn the_next_line_goes_on_from_the_shift_click_after_the_undo() {
    let mut app = document(Tool::Brush);
    testing::click(&mut app, FIRST, Modifiers::NONE);
    undo(&mut app);
    testing::click(&mut app, SECOND, Modifiers::SHIFT);
    testing::click(&mut app, END, Modifiers::SHIFT);
    assert!(line_from(&app, SECOND) && !line_from(&app, FIRST));
}

#[test]
fn without_an_undone_stroke_the_line_starts_at_the_last_stroke() {
    let both = [FIRST, SECOND];
    assert_eq!(joined(&both, |_| {}), [SECOND]);
    let redone = |app: &mut PhotocraftApp| {
        undo(app);
        app.run("edit.redo", json!({})).unwrap();
    };
    assert_eq!(joined(&both, redone), [SECOND], "undone and redone");
    let later_step = |app: &mut PhotocraftApp| {
        app.run("select.all", json!({})).unwrap();
    };
    assert_eq!(joined(&both, later_step), [SECOND], "after another command");
    let later_step_undone = |app: &mut PhotocraftApp| {
        app.run("select.all", json!({})).unwrap();
        undo(app);
    };
    assert_eq!(joined(&both, later_step_undone), [SECOND], "after another command that was undone");
    let resized = |app: &mut PhotocraftApp| {
        app.run("tools.setBrush", json!({"brush": {"size": 31}})).unwrap();
    };
    assert_eq!(joined(&both, resized), [SECOND], "after a size change");
    let new_layer = |app: &mut PhotocraftApp| {
        app.run("layer.new.layer", json!({})).unwrap();
    };
    assert_eq!(joined(&both, new_layer), [SECOND], "on another layer");
}

#[test]
fn the_history_brush_goes_on_from_its_own_last_stroke_left() {
    let history_brush = |clicks: &[[f64; 2]], between: fn(&mut PhotocraftApp)| joined_with(Tool::HistoryBrush, clicks, between);
    assert_eq!(history_brush(&[FIRST, SECOND], |_| {}), [SECOND], "no Undo");
    assert_eq!(history_brush(&[FIRST, SECOND], undo), [FIRST], "one of two undone");
    assert!(history_brush(&[SECOND], undo).is_empty(), "none left");
    let after_the_brush = |app: &mut PhotocraftApp| {
        pick(app, Tool::HistoryBrush);
        testing::click(app, SECOND, Modifiers::NONE);
        undo(app);
        testing::click(app, END, Modifiers::SHIFT);
        assert!(!line_from(app, SECOND), "no line from the undone click");
        undo(app);
    };
    assert!(joined(&[FIRST], after_the_brush).is_empty(), "the stroke left is the Brush's");
}

#[test]
fn a_stroke_that_paints_nothing_after_the_undo_starts_no_line() {
    for (tool, redo) in [Tool::Brush, Tool::HistoryBrush].into_iter().flat_map(|tool| [(tool, false), (tool, true)]) {
        let mut app = document(tool);
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 400, "height": 600})).unwrap();
        testing::click(&mut app, FIRST, Modifiers::NONE);
        testing::click(&mut app, SECOND, Modifiers::NONE);
        undo(&mut app);
        let before = app.session.active().unwrap().revision;
        testing::click(&mut app, THIRD, Modifiers::NONE);
        assert_eq!(app.session.active().unwrap().revision, before, "{tool:?}: outside the selection nothing is painted");
        if redo {
            app.run("edit.redo", json!({})).unwrap();
        }
        testing::click(&mut app, END, Modifiers::SHIFT);
        assert_eq!([FIRST, SECOND].map(|from| line_from(&app, from)), [!redo, redo], "{tool:?}, redone: {redo}");
    }
}

#[test]
fn a_stroke_moves_only_the_end_of_its_own_tool() {
    let ends = |app: &PhotocraftApp| app.session.active().unwrap().history.stroke_ends();
    let mut app = document(Tool::Brush);
    testing::click(&mut app, FIRST, Modifiers::NONE);
    let brush = ends(&app).brush;
    assert!(brush.is_some());
    pick(&mut app, Tool::HistoryBrush);
    testing::click(&mut app, SECOND, Modifiers::NONE);
    let both = ends(&app);
    assert_eq!(both.brush, brush, "the History Brush leaves the Brush's");
    assert!(both.history_brush.is_some_and(|end| Some(end) != brush));
    pick(&mut app, Tool::Eraser);
    app.ui.tool_options.erase_to_history = true;
    let before = app.session.active().unwrap().revision;
    testing::click(&mut app, FIRST, Modifiers::NONE);
    assert_ne!(app.session.active().unwrap().revision, before, "the Eraser erases to history");
    assert_eq!(ends(&app), both, "an Eraser stroke to history is no History Brush stroke");
}

#[test]
fn an_undo_inside_an_action_with_a_single_state_counts() {
    let play = |app: &mut PhotocraftApp| {
        app.run("actions.setHistory", json!({"singleState": true})).unwrap();
        let steps = ["edit.undo", "select.all"].iter().map(|id| ActionStep::new(*id, json!({}))).collect();
        app.session.actions_mut().list.push(Action::new("Steps", steps)).unwrap();
        let played = app.run("actions.play", json!({"action": "Steps"})).unwrap();
        assert_eq!(played["ran"], 2, "{played}");
    };
    assert_eq!(joined(&[FIRST, SECOND], play), [FIRST]);
}

#[test]
fn a_stroke_in_the_step_of_its_new_layer_counts() {
    let mut app = document(Tool::Brush);
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("prefs.set", json!({"values": {"general.createNewLayerWhenBrushing": true}})).unwrap();
    let layers = app.session.active().unwrap().doc.layers.len();
    testing::click(&mut app, FIRST, Modifiers::NONE);
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers + 1, "the stroke adds its layer");
    testing::click(&mut app, SECOND, Modifiers::NONE);
    undo(&mut app);
    testing::click(&mut app, END, Modifiers::SHIFT);
    assert!(line_from(&app, FIRST) && !line_from(&app, SECOND));
}
