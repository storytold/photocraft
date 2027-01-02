//! #12735: the Convert Point tool converts anchors on the targeted path only: the path selected in
//! the Paths panel or those of the selected shape layers (#33381). Another shape layer is left alone.

use egui::Modifiers;
use serde_json::{Value, json};

use super::PathRef;
use super::convert_point_history_tests::drag;
use crate::PhotocraftApp;
use crate::direct_select::edits::delete_anchor_targeted_path_tests::{group_shape, select_layer, select_saved_path, setup, shape_path, steps};
use crate::state::Tool;

const CORNER: [f64; 2] = [450.0, 100.0];
const PULLED: [f64; 2] = [490.0, 70.0];

fn active(app: &PhotocraftApp) -> Option<u64> {
    app.session.active().unwrap().active_layer.map(|l| l.0)
}

/// Whether the point `value` (a JSON pair) is within a thousandth of `want`: the pointer reaches the tool through screen
/// coordinates in single precision.
fn near(value: &Value, want: [f64; 2]) -> bool {
    value.as_array().is_some_and(|p| p.len() == 2 && p.iter().zip(want).all(|(got, want)| got.as_f64().is_some_and(|got| (got - want).abs() < 1e-3)))
}

/// The shape's knot at `CORNER`.
fn corner(app: &mut PhotocraftApp, shape: u64) -> Value {
    let path = shape_path(app, shape);
    let knots = path["subpaths"][0]["knots"].as_array().unwrap();
    knots.iter().find(|k| k["anchor"] == json!([450.0, 100.0])).unwrap().clone()
}

/// The gesture leaves the shape, the active layer and History as they were.
fn changes_nothing(app: &mut PhotocraftApp, shape: u64, gesture: impl FnOnce(&mut PhotocraftApp)) {
    let (before, layer, n) = (shape_path(app, shape), active(app), steps(app));
    gesture(app);
    assert_eq!(shape_path(app, shape), before);
    assert_eq!(active(app), layer);
    assert_eq!(steps(app), n);
}

#[test]
fn a_drag_from_the_corner_of_a_shape_that_is_not_active_changes_nothing() {
    let (mut app, shape) = setup(Tool::ConvertPoint);
    changes_nothing(&mut app, shape, |app| drag(app, CORNER, PULLED, Modifiers::NONE));
}

#[test]
fn a_drag_from_the_corner_of_the_active_shape_converts_it() {
    let (mut app, shape) = setup(Tool::ConvertPoint);
    select_layer(&mut app, shape);
    // The click draws the anchors; a drag from one that is not drawn moves it (#12743).
    drag(&mut app, CORNER, CORNER, Modifiers::NONE);
    let n = steps(&app);
    drag(&mut app, CORNER, PULLED, Modifiers::NONE);
    let knot = corner(&mut app, shape);
    assert!(near(&knot["out"], [490.0, 70.0]), "{knot}");
    assert!(near(&knot["in"], [410.0, 130.0]), "{knot}");
    assert_eq!(steps(&app), n + 1);
    assert_eq!(active(&app), Some(shape));
}

/// #33383: a drag is refused with an alert, a click on the smooth anchor without one. ⌘ is still Direct Selection.
#[test]
fn a_position_locked_shape_keeps_its_path() {
    let (mut app, shape) = setup(Tool::ConvertPoint);
    select_layer(&mut app, shape);
    // The click draws the anchors; a drag from one that is not drawn moves it (#12743).
    drag(&mut app, CORNER, CORNER, Modifiers::NONE);
    drag(&mut app, CORNER, PULLED, Modifiers::NONE);
    assert_eq!(corner(&mut app, shape)["smooth"], json!(true));
    app.run("layer.lockLayers", json!({"position": true})).unwrap();

    changes_nothing(&mut app, shape, |app| drag(app, CORNER, CORNER, Modifiers::NONE));
    assert!(!app.dialog_open());
    let n = steps(&app);
    drag(&mut app, [450.0, 250.0], [440.0, 260.0], Modifiers::COMMAND);
    assert_eq!(steps(&app), n + 1);
    app.run("layer.lockLayers", json!({"position": false})).unwrap();
    drag(&mut app, CORNER, CORNER, Modifiers::NONE);
    assert_eq!(corner(&mut app, shape)["smooth"], json!(false), "the same click converts without the lock");

    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    changes_nothing(&mut app, shape, |app| drag(app, [650.0, 100.0], [690.0, 70.0], Modifiers::NONE));
    let alerts = app.framework.dialogs.open_dialogs();
    let message = alerts.first().and_then(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string));
    assert!(message.is_some_and(|m| m.contains("layer is locked")));
}

#[test]
fn with_a_saved_path_selected_a_press_on_the_corner_of_a_shape_that_is_not_active_does_nothing() {
    let (mut app, shape) = setup(Tool::ConvertPoint);
    select_saved_path(&mut app);
    changes_nothing(&mut app, shape, |app| drag(app, CORNER, CORNER, Modifiers::NONE));
    changes_nothing(&mut app, shape, |app| drag(app, CORNER, PULLED, Modifiers::NONE));
}

#[test]
fn command_is_still_direct_selection_on_a_shape_that_is_not_active() {
    let (mut app, shape) = setup(Tool::ConvertPoint);
    drag(&mut app, CORNER, CORNER, Modifiers::COMMAND);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Layer(shape)));
}

#[test]
fn direct_selection_still_edits_a_shape_layer_that_is_not_active() {
    let (mut app, shape) = setup(Tool::DirectSelection);
    drag(&mut app, CORNER, CORNER, Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Layer(shape)));
}

#[test]
fn a_shape_inside_a_group_that_is_not_active_keeps_todays_behaviour() {
    let (mut app, shape) = setup(Tool::ConvertPoint);
    group_shape(&mut app, shape);
    let n = steps(&app);
    drag(&mut app, CORNER, PULLED, Modifiers::NONE);
    assert!(near(&corner(&mut app, shape)["out"], [490.0, 70.0]));
    assert_eq!(steps(&app), n + 1);
}

/// #33381: a drag converts the corner of either selected shape, the active one or not, and both stay selected.
#[test]
fn drags_from_the_corners_of_two_selected_shapes_convert_both() {
    let (mut app, upper) = setup(Tool::ConvertPoint);
    let mut rect = |y: i32| app.run("shape.create", json!({"kind": "rect", "rect": [450, y, 200, 100]})).unwrap()["layer"].as_u64().unwrap();
    let (lower, other) = (rect(300), rect(450));
    app.run("layer.select", json!({"layers": [upper, lower]})).unwrap();
    let selected = |app: &PhotocraftApp| app.session.active().unwrap().selected_layers().to_vec();
    let (before, n) = (selected(&app), steps(&app));
    assert_eq!(before.len(), 2);
    drag(&mut app, CORNER, PULLED, Modifiers::NONE);
    drag(&mut app, [650.0, 400.0], [690.0, 430.0], Modifiers::NONE);
    assert!(near(&corner(&mut app, upper)["out"], PULLED));
    let path = shape_path(&mut app, lower);
    assert!(path["subpaths"][0]["knots"].as_array().unwrap().iter().any(|k| near(&k["out"], [690.0, 430.0])), "{path}");
    assert_eq!((selected(&app), steps(&app)), (before, n + 2));
    changes_nothing(&mut app, other, |app| drag(app, [650.0, 550.0], [690.0, 580.0], Modifiers::NONE));

    // With a saved path selected in the Paths panel the selected shape that is not active is no target.
    select_saved_path(&mut app);
    let (idle, at) = if active(&app) == Some(upper) { (lower, [450.0, 300.0]) } else { (upper, [650.0, 250.0]) };
    changes_nothing(&mut app, idle, |app| drag(app, at, [at[0] + 40.0, at[1] - 30.0], Modifiers::NONE));
}

#[test]
fn a_work_path_that_is_not_shown_still_converts_as_today() {
    let (mut app, _) = setup(Tool::ConvertPoint);
    let path = json!({"subpaths": [{"closed": true, "knots": [[50, 450], [150, 450], [150, 550], [50, 550]]}]});
    app.run("path.set", json!({"path": path})).unwrap();
    // As after ⌘↩ or Load as Selection on the Work Path (#8459).
    crate::vector_ui::deselect_loaded_path(&mut app, "work");
    assert!(!crate::vector_ui::work_path_shown(&app));
    let n = steps(&app);
    drag(&mut app, [50.0, 450.0], [90.0, 420.0], Modifiers::NONE);
    assert_eq!(steps(&app), n + 1);
    let work = app.session.active().unwrap().doc.work_path.clone().unwrap();
    let knot = &work.subpaths[0].knots[0];
    assert!((knot.out_ctrl.x - 90.0).abs() < 1e-3 && (knot.out_ctrl.y - 420.0).abs() < 1e-3, "{:?}", knot.out_ctrl);
}
