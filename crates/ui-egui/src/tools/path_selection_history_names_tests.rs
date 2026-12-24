//! #13290: Path Selection's History names, as measured in the reference: a drag is "Drag Paths"
//! (some or all components, saved paths and shape layers), a Path Operations pick for the selected
//! components is "Set Operation" and Merge Shape Components is "Combine Path Components". Direct
//! Selection keeps its names, and so do the unmeasured Work Path drags.

use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::vector::{Path, PathOp};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const SQUARE: [[i32; 2]; 4] = [[100, 300], [300, 300], [300, 500], [100, 500]];
const TRIANGLE: [[i32; 2]; 3] = [[400, 300], [600, 300], [500, 500]];
const NONE: Modifiers = Modifiers::NONE;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::PathSelection;
    app.ui.extras.snap = false;
    app
}

/// The issue's "Path 1": a square and a triangle, targeted in the Paths panel.
fn with_path_1(app: &mut PhotocraftApp, name: &str) {
    let subpaths = json!([{"closed": true, "op": "combine", "knots": SQUARE}, {"closed": true, "op": "combine", "knots": TRIANGLE}]);
    app.run("path.set", json!({"name": name, "path": {"subpaths": subpaths}})).unwrap();
    app.ui.selected_path = Some(name.into());
}

fn saved(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.paths[0].path.clone()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn last_step(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_owned)
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    testing::press(app, from, NONE);
    testing::move_to(app, [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0], NONE);
    testing::move_to(app, to, NONE);
    testing::release(app, to, NONE);
}

fn click(app: &mut PhotocraftApp, at: [f64; 2]) {
    testing::press(app, at, NONE);
    testing::release(app, at, NONE);
}

/// One drag, one step named `name`.
fn assert_drag_step(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], name: &str) {
    let n = steps(app);
    drag(app, from, to);
    assert_eq!(steps(app), n + 1, "one History step ({})", app.ui.status);
    assert_eq!(last_step(app).as_deref(), Some(name));
}

#[test]
fn dragging_a_selected_or_an_unselected_subpath_is_drag_paths() {
    let mut app = app();
    with_path_1(&mut app, "Path 1");
    click(&mut app, [200.0, 400.0]);
    assert_drag_step(&mut app, [200.0, 400.0], [230.0, 420.0], "Drag Paths");
    assert_eq!(saved(&app).subpaths[0].knots[0].anchor.x, 130.0, "the square moved");
    // The triangle is not selected: the press selects it and the drag moves it.
    assert_drag_step(&mut app, [500.0, 350.0], [520.0, 360.0], "Drag Paths");
    assert_eq!(saved(&app).subpaths[1].knots[0].anchor.x, 420.0, "the triangle moved");
}

#[test]
fn dragging_a_whole_saved_path_is_drag_paths() {
    let mut app = app();
    app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": [{"closed": true, "knots": SQUARE}]}})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    assert_drag_step(&mut app, [200.0, 400.0], [230.0, 420.0], "Drag Paths");
    assert_eq!(saved(&app).subpaths[0].knots[0].anchor.x, 130.0);
}

#[test]
fn dragging_a_shape_layer_is_drag_paths() {
    let mut app = app();
    app.run("shape.create", json!({"kind": "rect", "rect": [550, 50, 200, 150], "fill": "#000000"})).unwrap();
    app.ui.selected_path = None;
    assert_drag_step(&mut app, [650.0, 125.0], [700.0, 175.0], "Drag Paths");

    // One of two components of a shape layer.
    let id = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("shape.create", json!({"kind": "rect", "rect": [100, 300, 100, 100], "addTo": id, "op": "combine"})).unwrap();
    click(&mut app, [150.0, 350.0]);
    assert_drag_step(&mut app, [150.0, 350.0], [160.0, 360.0], "Drag Paths");
}

/// Not measured: the Work Path keeps its names ("Drag Anchor Points" for some components, "Work
/// Path" for the whole path).
#[test]
fn work_path_drags_keep_their_names() {
    let mut app = app();
    with_path_1(&mut app, "work");
    click(&mut app, [200.0, 400.0]);
    assert_drag_step(&mut app, [200.0, 400.0], [230.0, 420.0], "Drag Anchor Points");

    let mut app = self::app();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": SQUARE}]}})).unwrap();
    app.ui.selected_path = Some("work".into());
    assert_drag_step(&mut app, [200.0, 400.0], [230.0, 420.0], "Work Path");
}

/// The vector tools' options bar for `tool`, laid out once.
fn bar(app: Box<PhotocraftApp>, tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1400.0, 400.0)).with_context(ctx).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                ui.horizontal(|ui| crate::vector_ui::options_bar(app, ui, tool));
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// Picks `entry` from the Path operations menu of `tool`'s bar: the step count before and the
/// harness after.
fn pick(app: Box<PhotocraftApp>, tool: Tool, entry: &str) -> (usize, Harness<'static, Box<PhotocraftApp>>) {
    let n = steps(&app);
    let mut h = bar(app, tool);
    h.get_by_label("Path operations").click();
    h.run_steps(3);
    h.get_by_label(entry).click();
    h.run_steps(3);
    (n, h)
}

fn assert_one_step(n: usize, h: &Harness<'_, Box<PhotocraftApp>>, name: &str) {
    let app = h.state();
    assert_eq!(steps(app), n + 1, "one History step ({})", app.ui.status);
    assert_eq!(last_step(app).as_deref(), Some(name));
}

#[test]
fn a_path_operation_for_selected_components_is_set_operation() {
    let mut app = app();
    with_path_1(&mut app, "Path 1");
    click(&mut app, [500.0, 350.0]);
    let (n, h) = pick(app, Tool::PathSelection, "Subtract Front Shape");
    assert_one_step(n, &h, "Set Operation");
    assert_eq!(saved(h.state()).subpaths[1].op, PathOp::Subtract);
}

/// The reference measured in #13290: picking an operation for the selected components changes
/// them, not the tool's own operation in the options bar.
#[test]
fn a_path_operation_for_selected_components_keeps_the_tools_operation() {
    let mut app = app();
    with_path_1(&mut app, "Path 1");
    app.ui.tool_options.pen_path_op = "combine".into();
    app.ui.tool_options.pen_path_mode_op = Some("combine".into());
    click(&mut app, [500.0, 350.0]);
    let (_, h) = pick(app, Tool::PathSelection, "Subtract Front Shape");
    let app = h.state();
    assert_eq!(saved(app).subpaths.iter().map(|s| s.op).collect::<Vec<_>>(), [PathOp::Combine, PathOp::Subtract], "{}", app.ui.status);
    assert_eq!(app.ui.tool_options.pen_path_op, "combine", "the tool's operation stays");
    assert_eq!(app.ui.tool_options.pen_path_mode_op.as_deref(), Some("combine"), "and so does the Path-mode value the path tools share (#12905)");
}

#[test]
fn merge_shape_components_from_path_selection_is_combine_path_components() {
    let mut app = app();
    with_path_1(&mut app, "Path 1");
    click(&mut app, [200.0, 400.0]);
    let (n, h) = pick(app, Tool::PathSelection, "Merge Shape Components");
    assert_one_step(n, &h, "Combine Path Components");
}

/// Direct Selection keeps its names for the same picks.
#[test]
fn direct_selection_keeps_its_names() {
    let anchored = || {
        let mut app = app();
        with_path_1(&mut app, "Path 1");
        app.ui.tool = Tool::DirectSelection;
        click(&mut app, [600.0, 300.0]);
        assert_eq!(app.ui.direct_selection.anchors, [[1, 1]], "a triangle anchor is selected");
        app
    };
    let (n, h) = pick(anchored(), Tool::DirectSelection, "Subtract Front Shape");
    assert_one_step(n, &h, "Path Operation");
    let (n, h) = pick(anchored(), Tool::DirectSelection, "Merge Shape Components");
    assert_one_step(n, &h, "Merge Shape Components");
}

/// The engine accepts each new name only where it belongs, and refuses others before editing.
#[test]
fn the_commands_accept_the_new_names_and_refuse_others() {
    let mut app = app();
    with_path_1(&mut app, "Path 1");
    let path = json!({"subpaths": [{"closed": true, "knots": SQUARE}]});
    app.run("path.set", json!({"name": "Path 1", "path": path, "historyName": "Drag Paths"})).unwrap();
    assert_eq!(last_step(&app).as_deref(), Some("Drag Paths"));
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [550, 50, 200, 150]})).unwrap()["layer"].as_u64().unwrap();
    app.run("shape.edit", json!({"layer": id, "move": [1, 1], "stepName": "Drag Paths"})).unwrap();
    assert_eq!(last_step(&app).as_deref(), Some("Drag Paths"));
    // A null `stepName` is the default name, an edit's own included.
    let line = app.run("shape.create", json!({"kind": "line", "from": [10, 10], "to": [100, 10], "weight": 4})).unwrap()["layer"].as_u64().unwrap();
    app.run("shape.edit", json!({"layer": line, "arrowEnd": true, "stepName": null})).unwrap();
    assert_eq!(last_step(&app).as_deref(), Some("Change Arrowhead End"));
    app.run("path.moveAnchors", json!({"name": "Path 1", "anchors": [[0, 0]], "move": [1, 1], "stepName": "Drag Paths"})).unwrap();
    assert_eq!(last_step(&app).as_deref(), Some("Drag Paths"));

    let n = steps(&app);
    let refused = [
        ("shape.edit", json!({"layer": id, "move": [1, 1], "stepName": "Set Operation"})),
        ("shape.edit", json!({"layer": id, "move": [1, 1], "stepName": 3})),
        ("shape.create", json!({"kind": "rect", "rect": [10, 10, 20, 20], "historyName": "Drag Paths"})),
        ("path.setOperation", json!({"name": "Path 1", "subpaths": [0], "op": "subtract", "stepName": "Drag Paths"})),
        ("path.mergeShapeComponents", json!({"name": "Path 1", "stepName": "Merge Shape Components"})),
        ("path.mergeShapeComponents", json!({"name": "Path 1", "stepName": null, "tolerance": "x"})),
        ("path.set", json!({"name": "Path 1", "path": path, "historyName": "Set Operation"})),
    ];
    for (id, params) in refused {
        assert!(app.run(id, params.clone()).is_err(), "{id} {params}");
    }
    assert_eq!(steps(&app), n, "nothing changed");
}
