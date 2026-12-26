//! #27743: with a selection over one shape layer the marquee's menu names its copy and cut rows after the shape.

use serde_json::json;

use super::count_tests::right_click;
use super::{Tool, row_label};
use crate::PhotocraftApp;

/// The copy and cut rows' labels in `tool`'s menu, opened inside a selection.
fn labels(app: &mut PhotocraftApp, tool: Tool) -> [&'static str; 2] {
    app.run("select.rect", json!({"x": 15, "y": 15, "width": 30, "height": 25})).unwrap();
    app.ui.tool = tool;
    app.sync_views();
    right_click(app, 20.0, 20.0);
    let menu = app.ui.canvas_tool_menu.as_ref().expect("the secondary click opened a tool menu");
    assert!(menu.has_selection);
    [row_label(app, menu, "Layer Via Copy", "layer.new.layerViaCopy"), row_label(app, menu, "Layer Via Cut", "layer.new.layerViaCut")]
}

#[test]
fn only_the_marquee_menu_over_one_shape_layer_names_the_shape() {
    const PLAIN: [&str; 2] = ["Layer Via Copy", "Layer Via Cut"];
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Pixels"})).unwrap();
    assert_eq!(labels(&mut app, Tool::RectMarquee), PLAIN, "a pixel layer");
    let shape = app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 50, 45], "fill": "#ff0000"})).unwrap()["layer"].clone();
    assert_eq!(labels(&mut app, Tool::RectMarquee), ["Shape Layer Via Copy", "Shape Layer Via Cut"]);
    for tool in [Tool::QuickSelection, Tool::ObjectSelection, Tool::MagicWand] {
        assert_eq!(labels(&mut app, tool), PLAIN, "{tool:?}");
    }
    // The shape is added last, so it stays the active layer.
    app.run("layer.select", json!({"layer": "Pixels"})).unwrap();
    app.run("layer.select", json!({"layer": shape, "mode": "add"})).unwrap();
    assert_eq!(app.session.active().unwrap().active_layer.map(|l| json!(l.0)), Some(shape));
    assert_eq!(labels(&mut app, Tool::RectMarquee), PLAIN, "several selected layers");
}

/// Free Transform on a copy still lifts the selected pixels of a shape layer.
#[test]
fn free_transform_on_a_copy_takes_the_selected_pixels_of_a_shape() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 50, 45], "fill": "#ff0000"})).unwrap();
    app.run("select.rect", json!({"x": 15, "y": 15, "width": 10, "height": 10})).unwrap();
    app.sync_views();
    crate::transform_tool::begin_copy(&mut app, &egui::Context::default()).unwrap();
    let st = app.session.active().unwrap();
    let copy = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(matches!(copy.content, photocraft_doc::LayerContent::Raster(_)));
}
