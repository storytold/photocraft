//! Command keys pressed while a painting stroke is held run nothing (#31184).

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{key, move_to, press, release};
use crate::state::Tool;

const NONE: Modifiers = Modifiers::NONE;

/// White Background and the layer "Paint", which holds a first stroke along y = 40.
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 200, "height": 150, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    app.ui.tool = tool;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"size": 20.0, "hardness": 1.0, "opacity": 1.0, "smoothing": {"amount": 0.0}}})).unwrap();
    app.sync_views();
    press(&mut app, [40.0, 40.0], NONE);
    move_to(&mut app, [160.0, 40.0], NONE);
    release(&mut app, [160.0, 40.0], NONE);
    app
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layer_count()
}

fn alpha(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().map_or(0.0, |s| s.rgba(x, y)[3])
}

#[test]
fn command_keys_during_a_held_stroke_run_nothing() {
    let keys = [
        (Key::Delete, NONE),
        (Key::Z, Modifiers::COMMAND),
        (Key::E, Modifiers::COMMAND),
        (Key::J, Modifiers::COMMAND),
        (Key::A, Modifiers::COMMAND),
        (Key::Num5, NONE),
        (Key::E, NONE),
    ];
    for tool in [Tool::Brush, Tool::Pencil] {
        let mut app = app(tool);
        let (before, count) = (steps(&app), layers(&app));
        let layer = app.session.active().unwrap().active_layer;
        press(&mut app, [40.0, 100.0], NONE);
        move_to(&mut app, [100.0, 100.0], NONE);
        for (k, mods) in keys {
            let what = format!("{tool:?}: {mods:?} {k:?}");
            key(&mut app, k, mods);
            assert_eq!((steps(&app), layers(&app)), (before, count), "{what}: ran during the stroke");
            assert_eq!((app.ui.tool, app.session.tools.brush.opacity), (tool, 1.0), "{what}: changed the tool");
        }
        move_to(&mut app, [160.0, 100.0], NONE);
        release(&mut app, [160.0, 100.0], NONE);

        assert_eq!(steps(&app), before + 1, "{tool:?}: the stroke is the one new state");
        assert_eq!(app.session.active().unwrap().active_layer, layer, "{tool:?}: the layer the stroke began on");
        for x in [40, 100, 160] {
            assert!(alpha(&app, x, 100) > 0.5, "{tool:?}: painted from start to end, x = {x}");
        }
        app.run("edit.undo", json!({})).unwrap();
        for x in [40, 100, 160] {
            assert_eq!(alpha(&app, x, 100), 0.0, "{tool:?}: one Undo takes the whole held stroke back, x = {x}");
        }
        assert!(alpha(&app, 100, 40) > 0.5, "{tool:?}: the first stroke is still there");
    }
}

#[test]
fn the_keys_work_again_after_the_release() {
    let mut app = app(Tool::Brush);
    let before = steps(&app);
    press(&mut app, [40.0, 100.0], NONE);
    key(&mut app, Key::Z, Modifiers::COMMAND);
    release(&mut app, [40.0, 100.0], NONE);
    assert_eq!(steps(&app), before + 1);
    key(&mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(steps(&app), before, "Undo takes the stroke back");
    key(&mut app, Key::Num5, NONE);
    assert_eq!(app.session.tools.brush.opacity, 0.5);
    key(&mut app, Key::Delete, NONE);
    assert_eq!(layers(&app), 1, "Delete removes the layer");
}

/// Automation can change the tool during its stroke, and the stroke's record then outlives the release (#27470): the
/// keys must not stay silent.
#[test]
fn a_stroke_left_open_by_a_tool_change_holds_no_keys() {
    let mut app = app(Tool::Brush);
    press(&mut app, [40.0, 100.0], NONE);
    app.ui.tool = Tool::Move;
    release(&mut app, [40.0, 100.0], NONE);
    let before = steps(&app);
    key(&mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(steps(&app), before - 1, "Undo runs once the button is up");
}

/// A tool letter held since before the stroke is let go during it: the previous tool still comes back afterwards.
#[test]
fn a_key_up_during_the_stroke_still_counts() {
    use craft::ui::runtime::commands::{CommandRef, FirePhase, FireSource, Fired};
    let mut app = app(Tool::Brush);
    let ctx = app.ctx().clone();
    let letter = |phase, at| {
        let command = crate::tool_shortcuts::pick_letter_id('E');
        [Fired::new(CommandRef::new(command), FireSource::Key, phase, at)]
    };
    super::run_fired(&mut app, &ctx, &letter(FirePhase::Press, 0.0));
    assert_eq!(app.ui.tool, Tool::Eraser);
    press(&mut app, [40.0, 40.0], NONE);
    super::run_fired(&mut app, &ctx, &letter(FirePhase::Release, 10.0));
    release(&mut app, [100.0, 40.0], NONE);
    crate::canvas::testing::shown(&mut app);
    assert_eq!(app.ui.tool, Tool::Brush, "the held letter's tool was temporary");
}
