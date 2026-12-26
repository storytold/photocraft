//! #25463: ⌘⌥ (Ctrl+Alt) held with a pen or anchor tool is the temporary Path Selection tool, as in the reference
//! application: a drag moves the whole component pressed, under the solid arrow. ⌘ alone stays Direct Selection.

use craft::behavior::{Cursor, PaintedCursor};
use egui::Modifiers;
use photocraft_doc::{LayerContent, LayerId, Path};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{move_to, press, release};
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

const TOOLS: [Tool; 6] = [Tool::Pen, Tool::FreeformPen, Tool::CurvaturePen, Tool::AddAnchorPoint, Tool::DeleteAnchorPoint, Tool::ConvertPoint];
const BOTH: Modifiers = Modifiers { alt: true, ..Modifiers::COMMAND };
const SAVED: &str = "Path 1";
const FIRST: [[f64; 2]; 4] = [[100.0, 100.0], [200.0, 100.0], [200.0, 200.0], [100.0, 200.0]];
const SECOND: [[f64; 2]; 4] = [[400.0, 300.0], [500.0, 300.0], [500.0, 400.0], [400.0, 400.0]];

/// An 800 × 600 document with one pixel layer and `tool`, and no path.
fn no_path(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#e02020"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    crate::canvas::testing::open_fitted(&mut app);
    app.ui.tool = tool;
    app
}

/// [`no_path`] with two closed squares saved as "Path 1", which is targeted.
fn setup(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = no_path(tool);
    let path = json!({"subpaths": [{"closed": true, "knots": FIRST}, {"closed": true, "knots": SECOND}]});
    app.run("path.set", json!({"name": SAVED, "path": path})).unwrap();
    app.ui.selected_path = Some(SAVED.into());
    app
}

/// A drag pressed with `held`; the keys are let go before the button when `let_go`.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], held: Modifiers, let_go: bool) {
    press(app, from, held);
    let mods = if let_go { Modifiers::NONE } else { held };
    move_to(app, [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0], mods);
    move_to(app, to, mods);
    release(app, to, mods);
}

fn saved(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.paths.iter().find(|p| p.name == SAVED).unwrap().path.clone()
}

/// How far each anchor of the two squares is from where it started, to the hundredth of a pixel.
fn moves(app: &PhotocraftApp) -> Vec<[f64; 2]> {
    moves_of(&saved(app))
}

/// [`moves`] for `path`, which began as the two squares.
fn moves_of(path: &Path) -> Vec<[f64; 2]> {
    let now = path.subpaths.iter().flat_map(|s| s.knots.iter().map(|k| [k.anchor.x, k.anchor.y]));
    let round = |v: f64| (v * 100.0).round() / 100.0 + 0.0;
    now.zip(FIRST.into_iter().chain(SECOND)).map(|(a, b)| [round(a[0] - b[0]), round(a[1] - b[1])]).collect()
}

/// [`moves`] when the first square alone moved by `d`.
fn first_moved(d: [f64; 2]) -> Vec<[f64; 2]> {
    [[d; 4], [[0.0; 2]; 4]].concat()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn ctrl_alt_drag_on_a_segment_moves_its_whole_component_in_one_step() {
    for tool in TOOLS {
        let mut app = setup(tool);
        let before = steps(&app);
        drag(&mut app, [150.0, 100.0], [180.0, 140.0], BOTH, false);
        assert_eq!(moves(&app), first_moved([30.0, 40.0]), "{tool:?}: the pressed component moved, the other stayed");
        assert_eq!(steps(&app), before + 1, "{tool:?}: one History step");
        assert_eq!(app.ui.tool, tool, "the tool stays selected");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(moves(&app), first_moved([0.0; 2]), "{tool:?}: one undo puts it back");
    }
}

#[test]
fn a_press_on_an_anchor_keeps_path_selection_after_the_keys_are_let_go() {
    for tool in TOOLS {
        let mut app = setup(tool);
        drag(&mut app, [100.0, 100.0], [130.0, 140.0], BOTH, true);
        assert_eq!(moves(&app), first_moved([30.0, 40.0]), "{tool:?}: the press chose the tool of the drag");
    }
}

#[test]
fn ctrl_alone_still_moves_one_anchor_after_a_ctrl_alt_drag() {
    for tool in TOOLS {
        let mut app = setup(tool);
        drag(&mut app, [150.0, 100.0], [180.0, 140.0], BOTH, false);
        drag(&mut app, [130.0, 140.0], [120.0, 120.0], Modifiers::COMMAND, false);
        let mut expected = first_moved([30.0, 40.0]);
        expected[0] = [20.0, 20.0];
        assert_eq!(moves(&app), expected, "{tool:?}: only the pressed anchor moved");
    }
}

#[test]
fn alt_pressed_during_a_ctrl_drag_does_not_move_the_component() {
    for tool in TOOLS {
        let mut app = setup(tool);
        press(&mut app, [100.0, 100.0], Modifiers::COMMAND);
        move_to(&mut app, [110.0, 110.0], Modifiers::COMMAND);
        move_to(&mut app, [120.0, 120.0], BOTH);
        release(&mut app, [120.0, 120.0], BOTH);
        assert_eq!(moves(&app)[1..], first_moved([0.0; 2])[1..], "{tool:?}: the other anchors stay");
        assert_eq!(moves(&app)[0], [20.0, 20.0], "{tool:?}: the pressed anchor follows to the release");
    }
}

#[test]
fn ctrl_alt_drag_on_a_pixel_layer_without_a_path_changes_nothing() {
    for tool in TOOLS {
        let mut app = no_path(tool);
        let (doc, before) = (app.session.active().unwrap().doc.clone(), steps(&app));
        drag(&mut app, [300.0, 300.0], [350.0, 340.0], BOTH, false);
        assert!(std::sync::Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "{tool:?}: the document is untouched");
        assert_eq!(steps(&app), before, "{tool:?}: no History step");
        assert!(app.ui.pen.is_none(), "{tool:?}: no path was begun");
    }
}

#[test]
fn ctrl_alt_drag_off_every_component_leaves_the_path() {
    for tool in TOOLS {
        let mut app = setup(tool);
        let before = steps(&app);
        drag(&mut app, [300.0, 250.0], [330.0, 290.0], BOTH, false);
        assert_eq!(moves(&app), first_moved([0.0; 2]), "{tool:?}: nothing was pressed, so nothing moved");
        assert_eq!(steps(&app), before, "{tool:?}: no History step");
    }
}

/// The path of the shape layer `id`.
fn shape(app: &PhotocraftApp, id: u64) -> Path {
    match &app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Shape(shape) => shape.path.clone(),
        _ => panic!("layer {id} is no shape"),
    }
}

#[test]
fn ctrl_alt_drag_on_an_inactive_shape_moves_the_pressed_component_alone() {
    for tool in TOOLS {
        for other_shape in [false, true] {
            let mut app = no_path(tool);
            let path = json!({"subpaths": [{"closed": true, "knots": FIRST}, {"closed": true, "knots": SECOND}]});
            let pressed = app.run("shape.create", json!({"kind": "path", "path": path, "fill": "#2050c0"})).unwrap()["layer"].as_u64().unwrap();
            // The active layer: another shape, or a pixel layer.
            let other = if other_shape {
                app.run("shape.create", json!({"kind": "rect", "rect": [600, 100, 100, 100], "fill": "#20c050"})).unwrap()["layer"].as_u64()
            } else {
                app.run("layer.new.layer", json!({})).unwrap();
                None
            };
            let before = other.map(|id| shape(&app, id));
            drag(&mut app, [150.0, 100.0], [180.0, 140.0], BOTH, false);
            assert_eq!(moves_of(&shape(&app, pressed)), first_moved([30.0, 40.0]), "{tool:?}: the pressed component alone moved");
            assert_eq!(other.map(|id| shape(&app, id)), before, "{tool:?}: the shape that was active stays");
        }
    }
}

/// An inactive shape layer of `path`, with the path `target` ("work" or a saved path) away from it selected in the
/// Paths panel, and that path.
fn shape_off_the_target(tool: Tool, target: &str, path: serde_json::Value) -> (Box<PhotocraftApp>, u64, Option<Path>) {
    let mut app = no_path(tool);
    let pressed = app.run("shape.create", json!({"kind": "path", "path": path, "fill": "#2050c0"})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let away = json!({"subpaths": [{"closed": true, "knots": [[600, 100], [700, 100], [700, 200]]}]});
    app.run("path.set", json!({"name": target, "path": away})).unwrap();
    app.ui.selected_path = Some(target.into());
    let path = panel_path(&app, target);
    assert!(path.is_some(), "{target} is there");
    (app, pressed, path)
}

fn panel_path(app: &PhotocraftApp, name: &str) -> Option<Path> {
    if name == "work" { app.session.active().unwrap().doc.work_path.clone() } else { Some(saved(app)) }
}

#[test]
fn ctrl_alt_drag_on_a_shape_off_the_selected_path_moves_the_shape() {
    for tool in TOOLS {
        for target in ["work", SAVED] {
            let squares = json!({"subpaths": [{"closed": true, "knots": FIRST}, {"closed": true, "knots": SECOND}]});
            let (mut app, pressed, before) = shape_off_the_target(tool, target, squares);
            drag(&mut app, [150.0, 100.0], [180.0, 140.0], BOTH, false);
            assert_eq!(moves_of(&shape(&app, pressed)), first_moved([30.0, 40.0]), "{tool:?}, {target}: the pressed component alone moved");
            assert_eq!(panel_path(&app, target), before, "{tool:?}: {target} stays");
        }
    }
}

#[test]
fn ctrl_alt_drag_in_the_hole_of_a_shape_changes_nothing() {
    let hole = [[130.0, 130.0], [170.0, 130.0], [170.0, 170.0], [130.0, 170.0]];
    for tool in TOOLS {
        for target in ["work", SAVED] {
            let ring = json!({"fillRule": "evenodd", "subpaths": [{"closed": true, "knots": FIRST}, {"closed": true, "op": "join", "knots": hole}]});
            let (mut app, pressed, before) = shape_off_the_target(tool, target, ring);
            let ring = shape(&app, pressed);
            assert_eq!(ring.components().len(), 1, "the hole belongs to the square's component");
            drag(&mut app, [150.0, 150.0], [180.0, 190.0], BOTH, false);
            assert_eq!(shape(&app, pressed), ring, "{tool:?}: the shape stays");
            assert_eq!(panel_path(&app, target), before, "{tool:?}: {target} stays");
            assert_eq!(app.ui.selected_path.as_deref(), Some(target), "{tool:?}: {target} is still the target");
        }
    }
}

#[test]
fn ctrl_alt_drag_on_a_locked_shape_keeps_the_selected_path() {
    // The shape tools lend Path Selection through the same press.
    for tool in TOOLS.into_iter().chain([Tool::Rectangle]) {
        for target in ["work", SAVED] {
            let (mut app, pressed, _) = shape_off_the_target(tool, target, json!({"subpaths": [{"closed": true, "knots": FIRST}]}));
            let active = active_layer(&app);
            app.run("layer.select", json!({"layer": pressed})).unwrap();
            app.run("layer.lockLayers", json!({"all": true})).unwrap();
            app.run("layer.select", json!({"layer": active})).unwrap();
            let before = shape(&app, pressed);
            drag(&mut app, [150.0, 100.0], [180.0, 140.0], BOTH, false);
            assert_eq!(shape(&app, pressed), before, "{tool:?}: the locked shape stays");
            assert_eq!(app.ui.selected_path.as_deref(), Some(target), "{tool:?}: {target} is still the target");
            assert_eq!(active_layer(&app), active, "{tool:?}: the active layer stays");
        }
    }
}

#[test]
fn ctrl_alt_press_on_an_unselected_shape_deselects_the_saved_path_with_active_layers() {
    // The shape tools lend Path Selection through the same press; with Select: Active Layers the shape is not one
    // Path Selection would pick, yet it can be edited and the press is on it, as before the lent press went its own way.
    for tool in TOOLS.into_iter().chain([Tool::Rectangle]) {
        let (mut app, pressed, _) = shape_off_the_target(tool, SAVED, json!({"subpaths": [{"closed": true, "knots": FIRST}]}));
        app.ui.tool_options.path_select_all_layers = false;
        let before = shape(&app, pressed);
        drag(&mut app, [150.0, 100.0], [180.0, 140.0], BOTH, false);
        assert_eq!(app.ui.selected_path, None, "{tool:?}: the press was on a shape, off the saved path");
        assert_eq!(shape(&app, pressed), before, "{tool:?}: Select: Active Layers does not pick the unselected shape");
    }
}

fn active_layer(app: &PhotocraftApp) -> u64 {
    app.session.active().unwrap().active_layer.unwrap().0
}

#[test]
fn a_ctrl_alt_click_on_the_selected_path_keeps_the_layer() {
    // The shape tools lend Path Selection through the same press.
    for tool in TOOLS.into_iter().chain([Tool::Rectangle]) {
        let mut app = setup(tool);
        app.run("shape.create", json!({"kind": "rect", "rect": [50, 50, 300, 200], "fill": "#2050c0"})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.ui.selected_path = Some(SAVED.into());
        let active = active_layer(&app);
        press(&mut app, [150.0, 100.0], BOTH);
        release(&mut app, [150.0, 100.0], BOTH);
        assert_eq!(active_layer(&app), active, "{tool:?}: the path was pressed, not the shape under it");
    }
}

/// The Work Path is the path a whole-path move would edit behind a Type Path, and a hidden shape in front of the Work
/// Path: neither moves for the path pressed.
#[test]
fn ctrl_alt_drag_moves_no_other_path_than_the_one_pressed() {
    for tool in TOOLS {
        let mut app = no_path(tool);
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": false, "knots": [[100, 20], [100, 180]]}]}})).unwrap();
        app.run("type.create", json!({"x": 20, "y": 70, "text": "On a path", "size": 24})).unwrap();
        app.run("type.attachToPath", json!({})).unwrap();
        app.ui.selected_path = None;
        let (work, before) = (panel_path(&app, "work"), steps(&app));
        assert!(work.is_some(), "the Work Path is there");
        assert!(matches!(crate::direct_select::active_paths(&app)[0].0, crate::direct_select::PathRef::TypePath(_)), "the Type Path is in front");
        drag(&mut app, [100.0, 100.0], [130.0, 140.0], BOTH, false);
        assert_eq!(panel_path(&app, "work"), work, "{tool:?}: the Work Path stays");
        assert_eq!(steps(&app), before, "{tool:?}: no History step");

        let mut app = no_path(tool);
        let rect = json!({"kind": "rect", "rect": [600, 100, 100, 100], "fill": "#20c050"});
        let hidden = app.run("shape.create", rect).unwrap()["layer"].as_u64().unwrap();
        app.run("layer.setProps", json!({"layer": hidden, "visible": false})).unwrap();
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": FIRST}]}})).unwrap();
        app.ui.selected_path = None;
        assert_eq!(active_layer(&app), hidden, "the hidden shape is active");
        let before = shape(&app, hidden);
        drag(&mut app, [150.0, 100.0], [180.0, 140.0], BOTH, false);
        assert_eq!(shape(&app, hidden), before, "{tool:?}: the hidden shape stays");
    }
}

#[test]
fn a_path_operation_picked_during_the_drag_leaves_the_component() {
    for tool in TOOLS {
        let mut app = setup(tool);
        press(&mut app, [450.0, 300.0], BOTH);
        move_to(&mut app, [465.0, 320.0], Modifiers::NONE);
        crate::path_components::set_op(&mut app, "subtract").unwrap();
        release(&mut app, [480.0, 340.0], Modifiers::NONE);
        assert_eq!(saved(&app).subpaths[1].op, photocraft_doc::PathOp::Combine, "{tool:?}: the pick is for the next path");
        assert_eq!(moves(&app), [[[0.0; 2]; 4], [[30.0, 40.0]; 4]].concat(), "{tool:?}: the drag goes on");
    }
}

#[test]
fn a_tool_switch_during_the_drag_ends_the_temporary_path_selection() {
    for tool in TOOLS {
        for other in [Tool::Brush, Tool::PathSelection] {
            let mut app = setup(tool);
            press(&mut app, [150.0, 100.0], BOTH);
            move_to(&mut app, [165.0, 120.0], BOTH);
            app.ui.tool = other;
            release(&mut app, [180.0, 140.0], Modifiers::NONE);
            app.ui.tool = tool;
            drag(&mut app, [100.0, 100.0], [120.0, 120.0], Modifiers::COMMAND, false);
            let mut expected = first_moved([0.0; 2]);
            expected[0] = [20.0, 20.0];
            assert_eq!(moves(&app), expected, "{tool:?} after {other:?}: ⌘ moves one anchor, not the component");
        }
    }
}

/// ⌘⌥ while a path is being drawn was not measured: it is not Path Selection, which would move the whole Work Path.
#[test]
fn ctrl_alt_on_a_path_being_drawn_leaves_its_other_anchors() {
    let mut app = no_path(Tool::Pen);
    for at in [[100.0, 100.0], [200.0, 100.0], [200.0, 200.0]] {
        press(&mut app, at, Modifiers::NONE);
        release(&mut app, at, Modifiers::NONE);
    }
    drag(&mut app, [100.0, 100.0], [130.0, 140.0], BOTH, false);
    let work = app.session.active().unwrap().doc.work_path.clone().expect("the path drawn");
    let last = work.subpaths[0].knots[2].anchor;
    assert!((last.x - 200.0).abs() < 0.01 && (last.y - 200.0).abs() < 0.01, "the last anchor stays: {last:?}");
}

#[test]
fn ctrl_alt_shows_the_solid_arrow_until_it_is_let_go() {
    let solid = Some(Cursor::Painted(PaintedCursor::arrow(false)));
    let mut h = harness(Tool::Pen);
    h.state_mut()
        .run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[60, 60], [160, 60], [160, 160], [60, 160]]}]}}))
        .unwrap();
    for tool in TOOLS {
        h.state_mut().ui.tool = tool;
        for (x, y) in [(110.0, 60.0), (300.0, 250.0)] {
            let mut cursor = |mods| {
                hover(&mut h, x, y, mods);
                h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
            };
            assert_eq!(cursor(BOTH), solid, "{tool:?} at {x},{y}");
            assert_ne!(cursor(Modifiers::NONE), solid, "{tool:?} at {x},{y}: the tool's own pointer again");
        }
    }
}
