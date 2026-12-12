//! #18450 review: the canvas shape menu enables Combine Shapes for one shape layer with several
//! subpaths and runs it with no parameters; that sets the operation of the layer's components, so
//! the engine command must keep accepting it.

use photocraft_doc::{LayerContent, PathOp};
use serde_json::json;

use super::tests::{app, open_here, pick};
use super::{available, rows};
use crate::state::Tool;

#[test]
fn subtract_front_shape_on_one_layer_with_two_subpaths_runs_from_the_canvas_menu() {
    let mut app = app();
    let square = |x: f64| {
        json!({"closed": true, "knots": [
            {"anchor": [x, 4], "in": [x, 4], "out": [x, 4]},
            {"anchor": [x + 8.0, 4], "in": [x + 8.0, 4], "out": [x + 8.0, 4]},
            {"anchor": [x + 8.0, 12], "in": [x + 8.0, 12], "out": [x + 8.0, 12]}
        ]})
    };
    let layer = app.run("shape.create", json!({"kind": "path", "path": {"subpaths": [square(4.0), square(10.0)]}})).unwrap()["layer"].as_u64().unwrap();
    assert!(open_here(&mut app, Tool::Pen, [28.0, 28.0]));
    let menu = app.ui.canvas_tool_menu.clone().expect("menu opens");
    assert!(rows(&menu).iter().flatten().any(|(_, id)| *id == "layer.combineShapes.subtractFrontShape"));
    assert!(available(&app, &menu, "layer.combineShapes.subtractFrontShape"), "the menu enables it for one layer with several subpaths");
    pick(&mut app, "layer.combineShapes.subtractFrontShape");
    let st = app.session.active().unwrap();
    let LayerContent::Shape(sh) = &st.doc.layer(photocraft_doc::LayerId(layer)).unwrap().content else { panic!("shape layer") };
    assert!(sh.path.subpaths.iter().any(|sp| sp.op != PathOp::Combine), "the row changed the components' operation: {:?}", app.ui.status);
}

/// A shape layer with two subpaths made the way the test above makes it.
fn two_subpath_shape(app: &mut crate::PhotocraftApp) -> u64 {
    let square = |x: f64| {
        json!({"closed": true, "knots": [
            {"anchor": [x, 4], "in": [x, 4], "out": [x, 4]},
            {"anchor": [x + 8.0, 4], "in": [x + 8.0, 4], "out": [x + 8.0, 4]},
            {"anchor": [x + 8.0, 12], "in": [x + 8.0, 12], "out": [x + 8.0, 12]}
        ]})
    };
    app.run("shape.create", json!({"kind": "path", "path": {"subpaths": [square(4.0), square(10.0)]}})).unwrap()["layer"].as_u64().unwrap()
}

/// The enabled row sends the active shape layer when a pixel layer is selected with it (#18450 review): the
/// engine refuses an untargeted call for that mixed selection.
#[test]
fn an_enabled_row_runs_on_the_active_shape_layer_when_a_pixel_layer_is_also_selected() {
    let mut app = app();
    let layer = two_subpath_shape(&mut app);
    app.run("layer.new.layer", json!({})).unwrap();
    let pixels = app.session.active().unwrap().active_layer.expect("the new layer is active").0;
    app.run("layer.select", json!({"layer": pixels})).unwrap();
    app.run("layer.select", json!({"layer": layer, "mode": "toggle"})).unwrap();
    let st = app.session.active().unwrap();
    assert!(st.selected_layers().len() > 1, "both layers are selected");
    assert_eq!(st.active_layer, Some(photocraft_doc::LayerId(layer)), "the shape layer is active");
    assert!(open_here(&mut app, Tool::Pen, [28.0, 28.0]));
    let menu = app.ui.canvas_tool_menu.clone().expect("menu opens");
    assert!(available(&app, &menu, "layer.combineShapes.subtractFrontShape"), "the row is enabled");
    pick(&mut app, "layer.combineShapes.subtractFrontShape");
    assert!(!app.ui.status_error, "the enabled row did not fail: {:?}", app.ui.status);
    let st = app.session.active().unwrap();
    let LayerContent::Shape(sh) = &st.doc.layer(photocraft_doc::LayerId(layer)).unwrap().content else { panic!("shape layer") };
    assert!(sh.path.subpaths.iter().any(|sp| sp.op != PathOp::Combine), "the components' operation changed");
}
