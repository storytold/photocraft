//! #13219: Direct Selection's options bar is the Path Selection bar: the same controls in the same
//! order, the Path operations button included, instead of a hint. Its operations act on the
//! components that have selected anchors.

use egui::accesskit::Toggled;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Path, PathOp};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const SAVED: &str = "Path 1";

/// A saved path of two squares (the second combined), targeted, with Direct Selection.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    let square = |x: f64, op: &str| json!({"closed": true, "op": op, "knots": [[x, 50.0], [x + 80.0, 50.0], [x + 80.0, 130.0], [x, 130.0]]});
    app.run("path.set", json!({"name": SAVED, "path": {"subpaths": [square(40.0, "combine"), square(200.0, "combine")]}})).unwrap();
    app.ui.selected_path = Some(SAVED.into());
    app.ui.tool = Tool::DirectSelection;
    app
}

fn saved(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.paths.iter().find(|p| p.name == SAVED).unwrap().path.clone()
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

fn open_path_operations(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    h.get_by_label("Path operations").click();
    h.run_steps(3);
}

/// With a saved path targeted and nothing selected, as measured: the Path operations button with
/// New Layer greyed and Exclude Overlapping Shapes checked, the Path-mode default (#12905); no
/// hint text.
#[test]
fn the_bar_shows_path_operations_instead_of_the_hint() {
    let mut h = bar(app(), Tool::DirectSelection);
    assert!(h.query_by_label_contains("Click: select anchor").is_none(), "no hint text");
    open_path_operations(&mut h);
    assert!(h.get_by_label("New Layer").accesskit_node().is_disabled(), "Direct Selection makes no shape layer");
    assert_eq!(h.get_by_label("Exclude Overlapping Shapes").accesskit_node().toggled(), Some(Toggled::True));
    assert!(!h.get_by_label("Merge Shape Components").accesskit_node().is_disabled(), "two components to merge");
}

/// New Layer stays greyed when the Pen was last in Shape mode: that setting is the Pen's.
#[test]
fn new_layer_stays_greyed_with_the_pen_in_shape_mode() {
    let mut app = app();
    app.ui.tool_options.vector_mode = craft::draw::ui::shape::VectorMode::Shape;
    let mut h = bar(app, Tool::DirectSelection);
    open_path_operations(&mut h);
    assert!(h.get_by_label("New Layer").accesskit_node().is_disabled());
    assert_eq!(h.get_by_label("Exclude Overlapping Shapes").accesskit_node().toggled(), Some(Toggled::True), "not the greyed New Layer");
}

/// With a saved path targeted both bars show Select: (#13272, #33164) first, at the same place, and Path operations after
/// the greyed H (#33507).
#[test]
fn select_leads_both_bars_and_path_operations_follows_h() {
    let bar_of = |tool: Tool| {
        let mut app = app();
        app.ui.tool = tool;
        let h = bar(app, tool);
        let x = |label: &str| h.get_by_label(label).rect().min.x;
        assert!(x("Select:") < x("H:") && x("H:") < x("Path operations"), "{tool:?}: Select:, H, then Path operations");
        x("Select:")
    };
    assert_eq!(bar_of(Tool::DirectSelection), bar_of(Tool::PathSelection));
}

/// #33164: Select: Active Layers keeps the tool to the selected layers' shapes, drawn and pressed alike, and choosing it
/// drops anchors selected on another layer's shape. All Layers takes any shape; the active one is edited in both.
#[test]
fn select_active_layers_edits_only_the_selected_layers_shapes() {
    let mut app = app();
    app.ui.selected_path = None;
    let inactive = two_component_shape(&mut app, 20.0);
    let active = two_component_shape(&mut app, 180.0);
    let shown = |app: &PhotocraftApp| crate::direct_select::edit_paths(app, craft::draw::ui::pen::BezierTool::Direct).1;
    let click = |app: &mut PhotocraftApp, y: f64| {
        tool_event(app, ToolEvent::Down { x: 40.0, y, pressure: 1.0 }, egui::Modifiers::NONE);
        tool_event(app, ToolEvent::Up { x: 40.0, y }, egui::Modifiers::NONE);
        let ds = &app.ui.direct_selection;
        ds.target.filter(|_| !ds.anchors.is_empty())
    };
    let layer = |id: u64| crate::direct_select::PathRef::Layer(id);

    assert_eq!(click(&mut app, 180.0), Some(layer(active)), "All Layers: the active shape");
    // A drag there and back: a click would make that layer the active one (#33489).
    tool_event(&mut app, ToolEvent::Down { x: 40.0, y: 20.0, pressure: 1.0 }, egui::Modifiers::NONE);
    for at in [60.0, 40.0] {
        tool_event(&mut app, ToolEvent::Move { x: at, y: at - 20.0, pressure: 1.0 }, egui::Modifiers::NONE);
    }
    tool_event(&mut app, ToolEvent::Up { x: 40.0, y: 20.0 }, egui::Modifiers::NONE);
    let ds = &app.ui.direct_selection;
    assert!(ds.target == Some(layer(inactive)) && !ds.anchors.is_empty(), "All Layers: another layer's shape");
    assert!(crate::direct_select::still_valid(&app, ds), "its anchors are selected");

    app.ui.tool_options.path_select_all_layers = false;
    assert!(!crate::direct_select::still_valid(&app, &app.ui.direct_selection), "its anchors are not selected any more");
    assert_eq!(shown(&app), [layer(active)], "only the active shape shows");
    let before = shape_path(&app, inactive);
    tool_event(&mut app, ToolEvent::Down { x: 40.0, y: 20.0, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 60.0, y: 40.0, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 60.0, y: 40.0 }, egui::Modifiers::NONE);
    assert_eq!(shape_path(&app, inactive), before, "Active Layers: a drag leaves another layer's shape alone");
    assert_eq!(click(&mut app, 20.0), None, "Active Layers: a click picks nothing on it");
    assert_eq!(click(&mut app, 180.0), Some(layer(active)), "Active Layers: the active shape");
    app.ui.tool = Tool::PathSelection;
    assert_eq!(shown(&app), [layer(active)], "the choice holds for the Direct Selection Path Selection lends");
    app.ui.tool = Tool::Pen;
    assert_eq!(shown(&app).len(), 2, "the one the Pen lends has no Select: choice");
    app.ui.tool = Tool::DirectSelection;

    app.run("layer.select", json!({"layers": [inactive, active]})).unwrap();
    assert_eq!(shown(&app).len(), 2, "every selected layer's shape shows");
}

/// #33164: a Path Selection component selection on another layer's shape is dropped too when Active Layers is chosen.
#[test]
fn select_active_layers_drops_a_component_selection_on_another_layers_shape() {
    let mut app = app();
    app.ui.selected_path = None;
    let other = two_component_shape(&mut app, 20.0);
    let selected = two_component_shape(&mut app, 180.0);
    app.ui.tool = Tool::PathSelection;
    crate::path_components::press(&mut app, [80.0, 220.0], false);
    let ds = &app.ui.direct_selection;
    assert_eq!(ds.target, Some(crate::direct_select::PathRef::Layer(selected)), "a component of the selected shape");
    assert!(ds.signature.is_some(), "a component selection");
    app.run("layer.select", json!({"layers": [other]})).unwrap();
    assert!(crate::direct_select::still_valid(&app, &app.ui.direct_selection), "All Layers: it holds on a layer that is not selected");

    app.ui.tool_options.path_select_all_layers = false;
    assert!(!crate::direct_select::still_valid(&app, &app.ui.direct_selection), "Active Layers: it is not offered any more");
}

/// A shape layer of two squares at `y`, 80 px each, active; its id.
fn two_component_shape(app: &mut PhotocraftApp, y: f64) -> u64 {
    app.run("shape.create", json!({"rect": [40, y, 80, 80], "stroke": null})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("shape.create", json!({"rect": [200, y, 80, 80], "addTo": id, "op": "combine"})).unwrap();
    id
}

fn shape_path(app: &PhotocraftApp, id: u64) -> Path {
    let st = app.session.active().unwrap();
    match &st.doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        photocraft_doc::LayerContent::Shape(sh) => sh.path.clone(),
        _ => panic!("not a shape layer"),
    }
}

/// Merge Shape Components merges the selected shape layer's components, as with Path Selection.
#[test]
fn merge_shape_components_acts_on_the_selected_shape_layer() {
    let mut app = app();
    app.ui.selected_path = None;
    two_component_shape(&mut app, 20.0);
    let steps = app.session.active().unwrap().history.past_len();
    let mut h = bar(app, Tool::DirectSelection);
    open_path_operations(&mut h);
    h.get_by_label("Merge Shape Components").click();
    h.run_steps(3);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps + 1, "{}", h.state().ui.status);
}

/// An anchor clicked on the second square selects it for the menu: Subtract Front Shape turns
/// that component into a hole, one History step; the first square keeps its operation.
#[test]
fn a_picked_operation_acts_on_the_component_with_a_selected_anchor() {
    let mut app = app();
    let mods = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: 280.0, y: 50.0, pressure: 1.0 }, mods);
    tool_event(&mut app, ToolEvent::Up { x: 280.0, y: 50.0 }, mods);
    assert_eq!(app.ui.direct_selection.anchors, [[1, 1]], "the anchor is selected");
    let steps = app.session.active().unwrap().history.past_len();
    let mut h = bar(app, Tool::DirectSelection);
    open_path_operations(&mut h);
    h.get_by_label("Subtract Front Shape").click();
    h.run_steps(3);
    let app = h.state();
    assert_eq!(saved(app).subpaths.iter().map(|s| s.op).collect::<Vec<_>>(), [PathOp::Combine, PathOp::Subtract]);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    assert_eq!(app.ui.direct_selection.anchors, [[1, 1]], "the anchor stays selected");
    assert_eq!(
        app.ui.tool_options.pen_path_mode_op.as_deref(),
        Some("subtract"),
        "the tool keeps it for the next path (Direct Selection, not measured in #13290)"
    );
}

/// The saved path is targeted, but the anchor is selected on the shape layer: Merge Shape
/// Components merges the shape layer's components and leaves the saved path alone.
#[test]
fn merge_shape_components_acts_on_the_path_with_selected_anchors() {
    let mut app = app();
    let id = two_component_shape(&mut app, 180.0);
    app.ui.selected_path = Some(SAVED.into());
    let mods = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: 40.0, y: 180.0, pressure: 1.0 }, mods);
    tool_event(&mut app, ToolEvent::Up { x: 40.0, y: 180.0 }, mods);
    assert_eq!(app.ui.direct_selection.target, Some(crate::direct_select::PathRef::Layer(id)), "the shape's anchor is selected");
    assert_eq!(app.ui.selected_path.as_deref(), Some(SAVED), "the saved path stays targeted");
    let (before, shape) = (saved(&app), shape_path(&app, id));
    let mut h = bar(app, Tool::DirectSelection);
    open_path_operations(&mut h);
    h.get_by_label("Merge Shape Components").click();
    h.run_steps(3);
    assert_eq!(saved(h.state()), before, "the saved path is unchanged");
    assert_ne!(shape_path(h.state(), id), shape, "{}", h.state().ui.status);
}

/// A marquee selects anchors on a shape layer that is not the active one: the picked operation
/// acts on that layer's component, not on the active layer.
#[test]
fn a_picked_operation_acts_on_anchors_marqueed_on_an_inactive_shape_layer() {
    let mut app = app();
    app.ui.selected_path = None;
    let inactive = two_component_shape(&mut app, 20.0);
    let active = two_component_shape(&mut app, 180.0);
    let mods = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: 190.0, y: 10.0, pressure: 1.0 }, mods);
    tool_event(&mut app, ToolEvent::Move { x: 290.0, y: 110.0, pressure: 1.0 }, mods);
    tool_event(&mut app, ToolEvent::Up { x: 290.0, y: 110.0 }, mods);
    assert_eq!(app.ui.direct_selection.target, Some(crate::direct_select::PathRef::Layer(inactive)), "the marquee selects its anchors");
    assert_eq!(app.session.active().unwrap().active_layer.map(|l| l.0), Some(active), "the other layer stays active");
    let other = shape_path(&app, active);
    let mut h = bar(app, Tool::DirectSelection);
    open_path_operations(&mut h);
    h.get_by_label("Subtract Front Shape").click();
    h.run_steps(3);
    let app = h.state();
    assert_eq!(shape_path(app, inactive).subpaths[1].op, PathOp::Subtract, "{}", app.ui.status);
    assert_eq!(shape_path(app, active), other, "the active layer is unchanged");
}
