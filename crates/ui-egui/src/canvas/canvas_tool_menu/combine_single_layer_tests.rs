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
