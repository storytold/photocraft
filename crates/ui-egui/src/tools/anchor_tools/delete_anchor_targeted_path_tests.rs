//! #12762: Delete Anchor Point edits only the targeted path: the path selected in the Paths panel
//! or the active shape layer's. A shape layer that is not active is left alone.

use craft::draw::ui::pen::{AnchorsShown, BezierTool};
use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::direct_select::{PathRef, edit_paths};
use crate::state::Tool;
use crate::vector_ui::overlay::overlay_paths;

/// 800 x 600, white Background, pixel layer "Red" active, and a shape layer from (450,100) to
/// (650,250) below it in the stack's activity (Red stays the active layer).
pub(crate) fn setup(tool: Tool) -> (Box<PhotocraftApp>, u64) {
    let (mut app, shape) = setup_asking(tool);
    // These tests predate the live-shape question (#12768) and keep testing targeting and locks.
    crate::dialogs::alerts::remember_skip(&mut app, crate::dialogs::live_shape_prompt::PREF);
    (app, shape)
}

/// [`setup`] with the live-shape question still on.
pub(super) fn setup_asking(tool: Tool) -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    let shape = app.run("shape.create", json!({"kind": "rect", "rect": [450, 100, 200, 150], "fill": "#3070c0"})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let red = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.renameLayer", json!({"layer": red.0, "name": "Red"})).unwrap();
    (app, shape)
}

pub(crate) fn shape_path(app: &mut PhotocraftApp, id: u64) -> Value {
    app.run("shape.info", json!({"layer": id})).unwrap()["path"].clone()
}

pub(crate) fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

pub(super) fn click(app: &mut PhotocraftApp, at: [f64; 2]) {
    testing::click(app, at, Modifiers::NONE);
}

pub(crate) fn select_saved_path(app: &mut PhotocraftApp) {
    let path = json!({"subpaths": [{"closed": true, "knots": [[50, 450], [150, 450], [150, 550], [50, 550]]}]});
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
}

pub(crate) fn select_layer(app: &mut PhotocraftApp, id: u64) {
    app.run("layer.select", json!({"layer": id})).unwrap();
}

/// Moves `shape` into a new group and makes Red the active layer again; returns the group's id.
pub(crate) fn group_shape(app: &mut PhotocraftApp, shape: u64) -> u64 {
    let red = app.session.active().unwrap().active_layer.unwrap();
    let group = app.run("layer.groupLayers", json!({"layer": shape})).unwrap()["layer"].as_u64().unwrap();
    select_layer(app, red.0);
    group
}

#[test]
fn a_click_on_the_corner_of_a_shape_that_is_not_active_changes_nothing() {
    let (mut app, shape) = setup(Tool::DeleteAnchorPoint);
    let (before, n) = (shape_path(&mut app, shape), steps(&app));
    click(&mut app, [650.0, 250.0]);
    assert_eq!(shape_path(&mut app, shape), before);
    assert_eq!(steps(&app), n);
}

/// #33484: selecting the shape layer, or a click on empty canvas, leaves only its outline. The first click on a corner
/// then selects it and shows the anchors without a step, and the second deletes it.
#[test]
fn the_first_click_on_the_active_shape_shows_its_anchors_and_the_second_deletes() {
    let (mut app, shape) = setup(Tool::DeleteAnchorPoint);
    select_layer(&mut app, shape);
    app.sync_views();
    let doc = app.session.active().unwrap().doc.id;
    let drawn = |app: &PhotocraftApp| {
        let (_, _, anchors) = overlay_paths(app, doc).into_iter().find(|(path, ..)| *path == PathRef::Layer(shape)).expect("its outline shows");
        anchors == AnchorsShown::All
    };
    let n = steps(&app);
    for _ in 0..2 {
        assert!(!drawn(&app));
        click(&mut app, [650.0, 250.0]);
        assert!(drawn(&app));
        assert_eq!(app.ui.direct_selection.anchors.len(), 1, "the corner is selected");
        click(&mut app, [550.0, 560.0]);
        assert_eq!(steps(&app), n, "no History step");
    }
    click(&mut app, [650.0, 250.0]);
    click(&mut app, [650.0, 250.0]);
    assert_eq!(shape_path(&mut app, shape)["subpaths"][0]["knots"].as_array().unwrap().len(), 3);
    assert_eq!(steps(&app), n + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Delete Anchor Point"));
    // An undo drops the anchor selection, not the drawn anchors.
    assert!(app.session.undo());
    app.sync_views();
    assert!(drawn(&app));
}

/// #33484: anchors another path tool drew are deleted by the first click. Selecting another layer and the shape again
/// leaves only its outline, so the next click only shows them.
#[test]
fn anchors_drawn_by_another_path_tool_stay_until_another_layer_is_selected() {
    let (mut app, shape) = setup(Tool::DirectSelection);
    let red = app.session.active().unwrap().active_layer.unwrap().0;
    let knots = |app: &mut PhotocraftApp| shape_path(app, shape)["subpaths"][0]["knots"].as_array().unwrap().len();
    select_layer(&mut app, shape);
    app.sync_views();
    app.ui.tool = Tool::DeleteAnchorPoint;
    click(&mut app, [650.0, 250.0]);
    assert_eq!(knots(&mut app), 3);

    select_layer(&mut app, red);
    app.sync_views();
    select_layer(&mut app, shape);
    app.sync_views();
    click(&mut app, [450.0, 100.0]);
    assert_eq!(app.ui.direct_selection.anchors.len(), 1, "the click selects the corner");
    assert_eq!(knots(&mut app), 3);
}

/// Anchors a path tool never displayed (its paths were hidden with Extras) are not remembered as drawn.
#[test]
fn anchors_that_were_never_displayed_with_extras_hidden_are_not_remembered_as_drawn() {
    let (mut app, shape) = setup(Tool::DirectSelection);
    let knots = |app: &mut PhotocraftApp| shape_path(app, shape)["subpaths"][0]["knots"].as_array().unwrap().len();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "view.extras", json!({})).unwrap();
    assert!(!app.ui.view.extras);
    select_layer(&mut app, shape);
    app.sync_views();
    app.ui.tool = Tool::DeleteAnchorPoint;
    app.sync_views();
    crate::menus::invoke(&mut app, &ctx, "view.extras", json!({})).unwrap();
    assert!(app.ui.view.extras);
    app.sync_views();
    let n = steps(&app);
    assert_eq!(app.canvas_tools.vector.drawn_shape, None, "before the click");
    click(&mut app, [650.0, 250.0]);
    assert_eq!(knots(&mut app), 4, "the first click deletes nothing");
    assert_eq!(app.ui.direct_selection.anchors.len(), 1, "the click selects the corner");
    assert_eq!(steps(&app), n, "no History step");
}

/// #12761: the corner the first click selected, while its anchors were still hidden, goes with Delete or Backspace; the
/// layer stays.
#[test]
fn delete_after_the_first_click_removes_the_selected_corner_not_the_layer() {
    use super::add_anchor_delete_key_tests::{layers, press};
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        let (mut app, shape) = setup(Tool::DeleteAnchorPoint);
        select_layer(&mut app, shape);
        app.sync_views();
        let (count, n) = (layers(&app), steps(&app));
        click(&mut app, [650.0, 250.0]);
        assert_eq!(app.ui.direct_selection.anchors.len(), 1, "{key:?}: the click selects the corner");
        press(&mut app, key);
        assert_eq!(layers(&app), count, "{key:?}: every layer is still there");
        assert_eq!(shape_path(&mut app, shape)["subpaths"][0]["knots"].as_array().unwrap().len(), 3, "{key:?}: the corner is gone");
        assert_eq!(steps(&app), n + 1, "{key:?}");
    }
}

/// The Pen draws the active shape's anchors beside a selected saved path, so they are still drawn when Delete Anchor
/// Point is picked and the shape's own path is chosen in the Paths panel.
#[test]
fn anchors_the_pen_drew_beside_a_selected_saved_path_stay_drawn() {
    let (mut app, shape) = setup(Tool::Pen);
    select_saved_path(&mut app);
    select_layer(&mut app, shape);
    app.sync_views();
    assert_eq!(app.ui.selected_path.as_deref(), Some("Path 1"));
    app.ui.tool = Tool::DeleteAnchorPoint;
    app.ui.selected_path = Some("layer".into());
    app.sync_views();
    assert!(app.canvas_tools.vector.drawn_shape.is_some(), "the Pen drew the shape's anchors");
    let n = steps(&app);
    click(&mut app, [650.0, 250.0]);
    assert_eq!(shape_path(&mut app, shape)["subpaths"][0]["knots"].as_array().unwrap().len(), 3);
    assert_eq!(steps(&app), n + 1);
}

/// Direct Selection and Convert Point edit the active shape's path beside a selected saved path or the Work Path and
/// draw its anchors there. Add Anchor Point edits only the selected path, so the shape's anchors stay hidden.
#[test]
fn anchors_direct_selection_and_convert_point_drew_beside_another_selected_path_stay_drawn() {
    for tool in [Tool::DirectSelection, Tool::ConvertPoint, Tool::AddAnchorPoint] {
        for selected in ["Path 1", "work"] {
            let (mut app, shape) = setup(tool);
            if selected == "work" {
                let path = json!({"subpaths": [{"closed": true, "knots": [[50, 450], [150, 450], [150, 550], [50, 550]]}]});
                app.run("path.set", json!({"path": path})).unwrap();
                app.ui.selected_path = Some("work".into());
            } else {
                select_saved_path(&mut app);
            }
            select_layer(&mut app, shape);
            app.sync_views();
            assert_eq!(app.ui.selected_path.as_deref(), Some(selected), "{tool:?}");
            app.ui.tool = Tool::DeleteAnchorPoint;
            app.ui.selected_path = Some("layer".into());
            app.sync_views();
            let drawn = tool != Tool::AddAnchorPoint;
            assert_eq!(app.canvas_tools.vector.drawn_shape.is_some(), drawn, "{tool:?} beside {selected}");
            let n = steps(&app);
            click(&mut app, [650.0, 250.0]);
            let knots = shape_path(&mut app, shape)["subpaths"][0]["knots"].as_array().unwrap().len();
            assert_eq!((knots, steps(&app)), if drawn { (3, n + 1) } else { (4, n) }, "{tool:?} beside {selected}");
        }
    }
}

/// The mark goes with its document: one reopened under the closed document's id shows its anchors again first.
#[test]
fn a_document_reopened_under_the_closed_ones_id_does_not_keep_the_drawn_anchors() {
    let (mut app, shape) = setup(Tool::DirectSelection);
    let knots = |app: &mut PhotocraftApp| shape_path(app, shape)["subpaths"][0]["knots"].as_array().unwrap().len();
    select_layer(&mut app, shape);
    app.sync_views();
    assert!(app.canvas_tools.vector.drawn_shape.is_some(), "Direct Selection drew the anchors");
    let copy = (*app.session.active().unwrap().doc).clone();
    // No sync runs between the close and the reopening, as within one command batch.
    drop(app.session.close(0));
    app.session.add_document(copy.clone(), None);
    assert_eq!(app.session.active().unwrap().doc.id, copy.id, "the reopened document takes the closed one's id");
    app.ui.tool = Tool::DeleteAnchorPoint;
    select_layer(&mut app, shape);
    app.sync_views();
    assert_eq!(app.canvas_tools.vector.drawn_shape, None);
    let n = steps(&app);
    click(&mut app, [650.0, 250.0]);
    assert_eq!(knots(&mut app), 4, "the first click deletes nothing");
    assert_eq!(steps(&app), n, "no History step");
}

#[test]
fn direct_selection_still_edits_a_shape_layer_that_is_not_active() {
    let (mut app, shape) = setup(Tool::DirectSelection);
    click(&mut app, [650.0, 250.0]);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Layer(shape)));
}

#[test]
fn with_a_saved_path_selected_a_click_on_the_active_shape_does_nothing() {
    let (mut app, shape) = setup(Tool::DeleteAnchorPoint);
    select_layer(&mut app, shape);
    select_saved_path(&mut app);
    let (before, n) = (shape_path(&mut app, shape), steps(&app));
    click(&mut app, [650.0, 250.0]);
    assert_eq!(shape_path(&mut app, shape), before);
    assert_eq!(steps(&app), n);
}

#[test]
fn with_the_work_path_selected_a_click_on_the_active_shape_does_nothing() {
    let (mut app, shape) = setup(Tool::DeleteAnchorPoint);
    select_layer(&mut app, shape);
    let path = json!({"subpaths": [{"closed": true, "knots": [[50, 450], [150, 450], [150, 550], [50, 550]]}]});
    app.run("path.set", json!({"path": path})).unwrap();
    app.ui.selected_path = Some("work".into());
    let (before, n) = (shape_path(&mut app, shape), steps(&app));
    click(&mut app, [650.0, 250.0]);
    assert_eq!(shape_path(&mut app, shape), before);
    assert_eq!(steps(&app), n);
}

/// #33480: with the group or another layer active the shape inside the group shows no anchors and a
/// click leaves it alone; with the shape itself active the tool edits it.
#[test]
fn a_shape_inside_a_group_is_edited_only_as_the_active_layer() {
    let (mut app, shape) = setup(Tool::DeleteAnchorPoint);
    let red = app.session.active().unwrap().active_layer.unwrap().0;
    let group = group_shape(&mut app, shape);
    for active in [red, group] {
        select_layer(&mut app, active);
        let (before, n) = (shape_path(&mut app, shape), steps(&app));
        assert!(edit_paths(&app, BezierTool::DeleteAnchor).1.is_empty(), "no outline or anchors are drawn");
        click(&mut app, [650.0, 250.0]);
        assert_eq!(shape_path(&mut app, shape), before);
        assert_eq!(steps(&app), n);
    }

    select_layer(&mut app, shape);
    let n = steps(&app);
    // #33484: the first click only shows the anchors, the second deletes.
    click(&mut app, [650.0, 250.0]);
    assert_eq!(steps(&app), n);
    click(&mut app, [650.0, 250.0]);
    assert_eq!(shape_path(&mut app, shape)["subpaths"][0]["knots"].as_array().unwrap().len(), 3);
    assert_eq!(steps(&app), n + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Delete Anchor Point"));
}

#[test]
fn a_shape_inside_a_hidden_group_is_not_edited() {
    let (mut app, shape) = setup(Tool::DeleteAnchorPoint);
    let group = group_shape(&mut app, shape);
    app.run("layer.setProps", json!({"layer": group, "visible": false})).unwrap();
    select_layer(&mut app, shape);
    let (before, n) = (shape_path(&mut app, shape), steps(&app));
    click(&mut app, [650.0, 250.0]);
    assert_eq!(shape_path(&mut app, shape), before);
    assert_eq!(steps(&app), n);
}
