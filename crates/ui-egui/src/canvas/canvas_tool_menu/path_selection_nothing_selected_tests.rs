//! #27735, measured on the reference: with Select: Active Layers a Path Selection click on another layer's shape keeps
//! the active shape layer but deselects its path: the outline goes and the canvas menu greys the path rows.

use egui::Modifiers;
use serde_json::json;

use super::tests::open_here;
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::direct_select::PathRef;
use crate::state::Tool;

const SHAPE_1: [f64; 2] = [100.0, 100.0];
const SHAPE_2: [f64; 2] = [350.0, 100.0];

fn click(app: &mut PhotocraftApp, at: [f64; 2]) {
    tool_event(app, ToolEvent::Down { x: at[0], y: at[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: at[0], y: at[1] }, Modifiers::NONE);
}

fn outline_shown(app: &PhotocraftApp, layer: u64) -> bool {
    let doc = app.session.active().unwrap().doc.id;
    crate::vector_ui::overlay::overlay_paths(app, doc).iter().any(|(path, ..)| *path == PathRef::Layer(layer))
}

/// The active layer's bounds, in whole pixels.
fn bounds(app: &PhotocraftApp) -> photocraft_geom::Rect {
    let st = app.session.active().unwrap();
    photocraft_engine::transform_cmds::transform_bounds(&st.doc, st.doc.layer(st.active_layer.unwrap()).unwrap())
}

/// Whether the scale box and the corner widgets show round the active live shape.
fn controls_shown(app: &PhotocraftApp) -> (bool, bool) {
    (crate::shape_controls::box_shows(app), !crate::shape_controls::corner_targets(app).is_empty())
}

/// `ui.inspect`'s label and enabled state of each path row, and Copy Fill's, in the menu a right-click opens.
fn rows(app: &mut PhotocraftApp) -> Vec<(String, bool)> {
    assert!(open_here(app, Tool::PathSelection, SHAPE_2));
    let inspected = crate::control::inspect(app, &app.ctx().clone());
    app.ui.canvas_tool_menu = None;
    let entries = inspected["canvasToolMenu"]["entries"].as_array().unwrap();
    ["path.delete", "edit.defineCustomShape", "path.toSelection", "path.transform", "path.style.copyFill"]
        .iter()
        .map(|id| {
            let entry = entries.iter().find(|e| e["id"] == *id).unwrap();
            (entry["label"].as_str().unwrap().to_owned(), entry["enabled"].as_bool().unwrap())
        })
        .collect()
}

#[test]
fn a_click_on_another_layers_shape_deselects_the_active_shapes_path() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    for x in [50, 300] {
        app.run("shape.create", json!({"kind": "rect", "rect": [x, 50, 100, 100], "fill": "#2050c0"})).unwrap();
    }
    app.ui.tool = Tool::PathSelection;
    app.ui.tool_options.path_select_all_layers = false;
    let state = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        (st.active_layer, st.revision, st.history.past_len())
    };
    let shape_2 = app.session.active().unwrap().active_layer.unwrap().0;

    click(&mut app, SHAPE_2);
    let (before, selected) = (state(&app), rows(&mut app));
    assert!(outline_shown(&app, shape_2));
    assert_eq!(controls_shown(&app), (true, true));

    click(&mut app, SHAPE_1);
    assert_eq!(state(&app), before, "the layer stays active and nothing is recorded");
    assert!(!outline_shown(&app, shape_2), "Shape 2's outline is hidden");
    assert_eq!(controls_shown(&app), (false, false), "and so are its box and corner widgets");
    let greyed = |label: &str| (label.to_owned(), false);
    let want = [greyed("Delete Path"), greyed("Define Custom Shape…"), greyed("Make Selection…"), greyed("Free Transform"), ("Copy Fill".to_owned(), true)];
    assert_eq!(rows(&mut app), want);

    click(&mut app, SHAPE_2);
    assert!(outline_shown(&app, shape_2), "a click on its own shape selects the path again");
    assert_eq!(controls_shown(&app), (true, true));
    assert_eq!(rows(&mut app), selected);

    click(&mut app, SHAPE_1);
    app.ui.tool = Tool::Move;
    crate::direct_select::cancel_stale(&mut app);
    app.ui.tool = Tool::PathSelection;
    assert!(outline_shown(&app, shape_2), "another tool ends it for good");

    // The same with the shape's own row selected in the Paths panel.
    app.ui.selected_path = Some("layer".into());
    click(&mut app, SHAPE_1);
    assert!(!outline_shown(&app, shape_2));
    assert_eq!(rows(&mut app), want);

    // Not measured, so as before: a drag from another shape moves the active one, whose outline shows.
    let bounds_before = bounds(&app);
    tool_event(&mut app, ToolEvent::Down { x: SHAPE_1[0], y: SHAPE_1[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 130.0, y: 100.0, pressure: 1.0 }, Modifiers::NONE);
    assert!(outline_shown(&app, shape_2), "the drag previews the path it moves");
    tool_event(&mut app, ToolEvent::Up { x: 130.0, y: 100.0 }, Modifiers::NONE);
    assert!(outline_shown(&app, shape_2), "and it stays shown");
    assert_ne!(state(&app), before, "the drag moved the shape");
    let moved = bounds(&app);
    assert_eq!(
        (moved.x0 - bounds_before.x0, moved.x1 - bounds_before.x1, moved.y0 - bounds_before.y0, moved.y1 - bounds_before.y1),
        (30, 30, 0, 0),
        "by the drag's travel, from (100, 100) to (130, 100)"
    );
}

#[test]
fn a_cancelled_press_on_the_active_shape_keeps_the_path_deselected() {
    use crate::canvas::testing;

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    for x in [50, 300] {
        app.run("shape.create", json!({"kind": "rect", "rect": [x, 50, 100, 100], "fill": "#2050c0"})).unwrap();
    }
    app.ui.tool = Tool::PathSelection;
    app.ui.tool_options.path_select_all_layers = false;
    let shape_2 = app.session.active().unwrap().active_layer.unwrap().0;

    click(&mut app, SHAPE_2);
    click(&mut app, SHAPE_1);
    assert!(!outline_shown(&app, shape_2));

    // The press on its own shape shows the outline for the drag, and Esc takes the press back.
    testing::press(&mut app, SHAPE_2, Modifiers::NONE);
    testing::move_to(&mut app, [SHAPE_2[0] + 20.0, SHAPE_2[1]], Modifiers::NONE);
    assert!(outline_shown(&app, shape_2), "the press shows the outline while it lasts");
    testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
    testing::release(&mut app, [SHAPE_2[0] + 20.0, SHAPE_2[1]], Modifiers::NONE);
    assert!(!outline_shown(&app, shape_2), "a cancelled press changes nothing: the path stays deselected");
    assert_eq!(controls_shown(&app), (false, false));

    // A press that is released selects it, as before.
    click(&mut app, SHAPE_2);
    assert!(outline_shown(&app, shape_2));
}

#[test]
fn a_drag_that_comes_back_to_the_press_is_no_click() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    for x in [50, 300] {
        app.run("shape.create", json!({"kind": "rect", "rect": [x, 50, 100, 100], "fill": "#2050c0"})).unwrap();
    }
    app.ui.tool = Tool::PathSelection;
    app.ui.tool_options.path_select_all_layers = false;
    let shape_2 = app.session.active().unwrap().active_layer.unwrap().0;

    click(&mut app, SHAPE_2);
    let bounds_before = bounds(&app);
    tool_event(&mut app, ToolEvent::Down { x: SHAPE_1[0], y: SHAPE_1[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 130.0, y: 100.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: SHAPE_1[0], y: SHAPE_1[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: SHAPE_1[0], y: SHAPE_1[1] }, Modifiers::NONE);
    assert!(outline_shown(&app, shape_2), "a drag back to the press does not deselect the path, as before");
    assert_eq!(controls_shown(&app), (true, true));
    assert_eq!(bounds(&app), bounds_before, "and it moves nothing");

    click(&mut app, SHAPE_1);
    assert!(!outline_shown(&app, shape_2), "a plain click still does");
}
