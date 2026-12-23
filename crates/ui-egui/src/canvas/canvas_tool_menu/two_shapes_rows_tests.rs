//! #27737: Path Selection with two shape layers selected offers Combine Shapes and Delete Path, and greys the
//! Copy rows.

use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use super::tests::{app, open_here, pick};
use super::{CanvasToolMenu, available};
use crate::PhotocraftApp;
use crate::state::Tool;

const COMBINE: [&str; 4] = [
    "layer.combineShapes.unite",
    "layer.combineShapes.subtractFrontShape",
    "layer.combineShapes.intersectShapeAreas",
    "layer.combineShapes.excludeOverlappingShapes",
];

fn square(x: f64) -> Value {
    json!({"closed": true, "knots": [
        {"anchor": [x, 4], "in": [x, 4], "out": [x, 4]},
        {"anchor": [x + 8.0, 4], "in": [x + 8.0, 4], "out": [x + 8.0, 4]},
        {"anchor": [x + 8.0, 12], "in": [x + 8.0, 12], "out": [x + 8.0, 12]}
    ]})
}

fn shape(app: &mut PhotocraftApp, x: f64) -> u64 {
    let params = json!({"kind": "path", "path": {"subpaths": [square(x)]}, "stroke": {"width": 1, "color": "#000000"}});
    app.run("shape.create", params).unwrap()["layer"].as_u64().unwrap()
}

/// A saved path and two selected shape layers (the second one active), with the Path Selection menu open.
fn two_selected_shapes() -> (Box<PhotocraftApp>, CanvasToolMenu, [u64; 2]) {
    let mut app = app();
    app.run("path.set", json!({"name": "Keep", "path": {"subpaths": [square(2.0)]}})).unwrap();
    let ids = [shape(&mut app, 4.0), shape(&mut app, 16.0)];
    app.run("layer.select", json!({"layer": ids[0]})).unwrap();
    app.run("layer.select", json!({"layer": ids[1], "mode": "toggle"})).unwrap();
    app.ui.selected_path = None; // the saved path is not targeted
    assert!(open_here(&mut app, Tool::PathSelection, [28.0, 28.0]));
    let menu = app.ui.canvas_tool_menu.clone().expect("menu opens");
    (app, menu, ids)
}

#[test]
fn two_shape_layers_enable_combine_and_delete_and_grey_copy() {
    let (app, menu, _) = two_selected_shapes();
    for command in COMBINE {
        assert!(available(&app, &menu, command), "{command}");
    }
    assert!(available(&app, &menu, "path.delete"));
    assert!(!available(&app, &menu, "path.style.copyFill"));
    assert!(!available(&app, &menu, "path.style.copyStroke"));
}

#[test]
fn one_stroked_shape_layer_keeps_both_copy_rows() {
    let mut app = app();
    shape(&mut app, 4.0);
    assert!(open_here(&mut app, Tool::PathSelection, [28.0, 28.0]));
    let menu = app.ui.canvas_tool_menu.clone().expect("menu opens");
    assert!(available(&app, &menu, "path.style.copyFill"));
    assert!(available(&app, &menu, "path.style.copyStroke"));
}

#[test]
fn unite_shapes_merges_the_two_layers() {
    let (mut app, _, ids) = two_selected_shapes();
    pick(&mut app, "layer.combineShapes.unite");
    assert!(!app.ui.status_error, "{:?}", app.ui.status);
    let doc = &app.session.active().unwrap().doc;
    let left = ids.iter().filter(|id| doc.layer(LayerId(**id)).is_some_and(|l| matches!(l.content, LayerContent::Shape(_)))).count();
    assert_eq!(left, 1);
}

#[test]
fn delete_path_deletes_the_active_shape_layer_and_keeps_the_saved_path() {
    let (mut app, _, ids) = two_selected_shapes();
    pick(&mut app, "path.delete");
    assert!(!app.ui.status_error, "{:?}", app.ui.status);
    let doc = &app.session.active().unwrap().doc;
    assert!(doc.layer(LayerId(ids[1])).is_none());
    assert!(doc.layer(LayerId(ids[0])).is_some());
    assert!(doc.paths.iter().any(|p| p.name == "Keep"));
}
