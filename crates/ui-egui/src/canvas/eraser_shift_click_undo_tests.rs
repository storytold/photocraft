//! #28495: After a step back through History the Eraser forgets the last point, so the next ⇧-click makes a lone mark.
//! Every Eraser mode (#33103) and the Pencil (#33044) follow this rule.

use craft::automation::actions::ActionStep;
use egui::{Key, Modifiers};
use photocraft_engine::actions_cmds::{Action, ActionsExt};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

// Click inside the named pixels, away from the even-sized Block tip's nearest-corner tie.
// `OTHER` is on the sampled row, left of `FIRST`: a line from it to `SECOND` crosses every pixel the tests read between them.
const FIRST: [f64; 2] = [100.75, 300.75];
const OTHER: [f64; 2] = [50.75, 300.75];
const SECOND: [f64; 2] = [300.75, 300.75];

fn document(mode: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 16, "hardness": 1.0}})).unwrap();
    app.session.tools.brush.smoothing.amount = 0.0;
    crate::tool_memory::select(&mut app, Tool::Eraser);
    app.ui.tool_options.eraser_mode = mode.into();
    app.sync_views();
    testing::shown(&mut app);
    let scale = app.canvas_ppp();
    let view = &mut app.ui.views[0];
    view.zoom = scale;
    view.clear_pending();
    testing::shown(&mut app);
    app
}

/// Whether the active layer's pixel (`x`, 300) is erased.
fn erased(app: &PhotocraftApp, x: i32) -> bool {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, 300)[3] < 0.1
}

fn undo(app: &mut PhotocraftApp) {
    let before = app.session.active().unwrap().history.current_id();
    testing::key(app, Key::Z, Modifiers::COMMAND);
    assert_ne!(app.session.active().unwrap().history.current_id(), before, "the key undid a step");
}

/// Clicks at `FIRST`, does `between`, ⇧-clicks at `SECOND`: whether a line joins the two.
fn joins(mode: &str, between: impl FnOnce(&mut PhotocraftApp)) -> bool {
    joins_in(document(mode), between)
}

fn joins_in(mut app: Box<PhotocraftApp>, between: impl FnOnce(&mut PhotocraftApp)) -> bool {
    let mode = app.ui.tool_options.eraser_mode.clone();
    testing::click(&mut app, FIRST, Modifiers::NONE);
    assert!(erased(&app, 100), "{mode}: the first click erases");
    between(&mut app);
    testing::click(&mut app, SECOND, Modifiers::SHIFT);
    assert!(erased(&app, 300), "{mode}: the ⇧-click erases");
    let gap: Vec<_> = (120..=280).map(|x| erased(&app, x)).collect();
    assert!(gap.iter().all(|e| *e == gap[0]), "{mode}: a whole line or none");
    gap[0]
}

#[test]
fn a_step_through_history_ends_the_block_erasers_line() {
    assert!(!joins("block", undo), "undone");
    assert!(
        !joins("block", |app| {
            undo(app);
            app.run("edit.redo", json!({})).unwrap();
        }),
        "undone and redone"
    );
    assert!(
        !joins("block", |app| {
            testing::click(app, OTHER, Modifiers::NONE);
            undo(app);
        }),
        "only the last of two clicks undone"
    );
    assert!(
        !joins("block", |app| {
            undo(app);
            app.run("layer.new.layer", json!({})).unwrap();
            app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
        }),
        "undone and replaced by other steps"
    );
    for redo in [false, true] {
        let later_step = |app: &mut PhotocraftApp| {
            app.run("select.all", json!({})).unwrap();
            undo(app);
            if redo {
                app.run("edit.redo", json!({})).unwrap();
            }
        };
        assert!(!joins("block", later_step), "a later step undone, redone: {redo}");
    }
}

#[test]
fn a_step_after_the_undo_in_non_linear_history_keeps_the_line_off() {
    let new_step = |app: &mut PhotocraftApp| {
        undo(app);
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    };
    let mut app = document("block");
    app.session.active_mut().unwrap().history.non_linear = true;
    assert!(!joins_in(app, new_step), "undone and followed by a new layer");

    let mut app = document("block");
    app.session.active_mut().unwrap().history.non_linear = true;
    let redone_after = |app: &mut PhotocraftApp| {
        undo(app);
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
        app.run("edit.undo", json!({})).unwrap();
        app.run("edit.redo", json!({})).unwrap();
    };
    assert!(!joins_in(app, redone_after), "undone, followed by a new layer that was undone and redone");
}

#[test]
fn a_change_that_leaves_the_clicks_state_current_or_held_keeps_the_line() {
    assert!(
        joins("block", |app| {
            app.run("history.setSource", json!({"state": 0})).unwrap();
        }),
        "a History Brush source set between the clicks"
    );
    let mut app = document("block");
    app.session.active_mut().unwrap().history.non_linear = true;
    assert!(
        joins_in(app, |app| {
            let row = app.session.active().unwrap().history.past_len();
            app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
            app.run("history.deleteState", json!({"state": row})).unwrap();
        }),
        "the click's row deleted from the History panel"
    );
}

#[test]
fn a_click_dropped_for_the_state_limit_keeps_the_line() {
    let mut app = document("block");
    app.run("history.setSource", json!({"state": 0})).unwrap();
    assert!(
        joins_in(app, |app| {
            app.session.active_mut().unwrap().history.max_states = 2;
            app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
        }),
        "the click's state dropped behind a pinned source"
    );
}

#[test]
fn the_shift_click_after_the_lone_mark_draws_a_line_from_it() {
    let mut app = document("block");
    testing::click(&mut app, FIRST, Modifiers::NONE);
    undo(&mut app);
    testing::click(&mut app, SECOND, Modifiers::SHIFT);
    testing::click(&mut app, [500.75, 300.75], Modifiers::SHIFT);
    assert!((300..=500).all(|x| erased(&app, x)), "the line joins the two ⇧-clicks");
    assert!((90..=280).all(|x| !erased(&app, x)), "nothing reaches back to the undone click");
}

#[test]
fn without_a_step_back_the_line_is_drawn() {
    assert!(joins("block", |_| {}), "nothing between the clicks");
    let hide_and_show = |app: &mut PhotocraftApp| {
        let st = app.session.active().unwrap();
        let background = st.doc.background().unwrap().id.0;
        for visible in [false, true] {
            app.run("layer.setProps", json!({"layer": background, "visible": visible})).unwrap();
        }
    };
    assert!(joins("block", hide_and_show), "another layer hidden and shown");
    let select_all = |app: &mut PhotocraftApp| {
        app.run("select.all", json!({})).unwrap();
    };
    assert!(joins("block", select_all), "a later step");
    let taken_back = |app: &mut PhotocraftApp| {
        app.run("select.all", json!({})).unwrap();
        assert!(app.session.rollback(), "the step is taken back");
    };
    assert!(joins("block", taken_back), "a later step that failed and was taken back");
}

#[test]
fn an_action_with_an_undo_ends_the_line_also_as_a_single_state() {
    let line = |single: bool, steps: &[&str]| {
        let play = |app: &mut PhotocraftApp| {
            app.run("actions.setHistory", json!({"singleState": single})).unwrap();
            let count = steps.len();
            let steps = steps.iter().map(|id| ActionStep::new(*id, json!({}))).collect();
            app.session.actions_mut().list.push(Action::new("Steps", steps)).unwrap();
            let played = app.run("actions.play", json!({"action": "Steps"})).unwrap();
            assert_eq!(played["ran"], count, "{played}");
        };
        joins("block", play)
    };
    for single in [false, true] {
        assert!(line(single, &["select.all"]), "no step back, single state: {single}");
        assert!(!line(single, &["select.all", "edit.undo"]), "nothing left changed, single state: {single}");
        assert!(!line(single, &["select.all", "edit.undo", "select.all"]), "one step left, single state: {single}");
    }
}

/// #33103: Brush and Pencil mode follow Block mode's rule.
#[test]
fn undo_ends_the_other_modes_line() {
    for mode in ["brush", "pencil"] {
        assert!(joins(mode, |_| {}), "{mode}: nothing between the clicks");
        assert!(!joins(mode, undo), "{mode}: undone, no click left");
        let last_undone = |app: &mut PhotocraftApp| {
            testing::click(app, OTHER, Modifiers::NONE);
            undo(app);
        };
        assert!(!joins(mode, last_undone), "{mode}: only the last of two clicks undone");
    }
}

/// #33044: the Pencil's line ends with an Undo too, whether or not an earlier click is left.
#[test]
fn undo_ends_the_pencils_line() {
    let joins = |between: &dyn Fn(&mut PhotocraftApp)| {
        let mut app = document("block");
        crate::tool_memory::select(&mut app, Tool::Pencil);
        testing::click(&mut app, FIRST, Modifiers::NONE);
        between(&mut app);
        testing::click(&mut app, SECOND, Modifiers::SHIFT);
        let st = app.session.active().unwrap();
        let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        // The layers are red and white; the Pencil draws in black.
        let drawn = |x| surface.rgba(x, 300)[0] < 0.1;
        assert!(drawn(300), "the ⇧-click paints");
        drawn(200)
    };
    assert!(joins(&|_| {}), "nothing between the clicks");
    let other_layer = |app: &mut PhotocraftApp| {
        let background = app.session.active().unwrap().doc.background().unwrap().id.0;
        app.run("layer.select", json!({"layer": background})).unwrap();
    };
    assert!(joins(&other_layer), "another layer selected");
    assert!(!joins(&undo), "undone, no click left");
    let last_undone = |app: &mut PhotocraftApp| {
        testing::click(app, OTHER, Modifiers::NONE);
        undo(app);
    };
    assert!(!joins(&last_undone), "only the last of two clicks undone");
}
