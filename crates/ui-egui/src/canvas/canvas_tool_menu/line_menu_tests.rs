//! #13249: in Shape mode a right-click on the canvas with the Line tool opens the shape and path
//! menu, as measured in the reference application over a pixel layer. The menu over a shape layer is
//! checked with the Ellipse (`ellipse_menu_tests`), where it opens and what its path rows run with
//! the Rectangle (`rectangle_menu_tests`).

use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::{Value, json};

use super::tests::{app, harness, open_here, pick, right_click};
use crate::PhotocraftApp;
use crate::state::Tool;
use craft::draw::ui::VectorMode;

/// A pixel layer filled red, active, with the Line tool selected in Shape mode.
fn pixel_layer() -> Box<PhotocraftApp> {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.ui.tool = Tool::Line;
    assert_eq!(app.ui.tool_options.shape_mode, VectorMode::Shape, "Shape is the default mode");
    app
}

/// Right-click the middle of the canvas (empty, away from the line): the open menu's entries as
/// `ui.inspect` lists them.
fn right_click_entries(h: &mut Harness<'static, Box<PhotocraftApp>>) -> Vec<Value> {
    let center = h.state().last_canvas_rect.center();
    right_click(h, center, Modifiers::NONE);
    let inspected = crate::control::inspect(h.state(), &h.ctx);
    assert_eq!(inspected["canvasToolMenu"]["tool"], json!("Line"));
    inspected["canvasToolMenu"]["entries"].as_array().cloned().unwrap_or_default()
}

/// The entries' labels, a separator as `None`.
pub(super) fn shown(entries: &[Value]) -> Vec<Option<String>> {
    entries.iter().map(|e| if e["separator"] == json!(true) { None } else { e["label"].as_str().map(String::from) }).collect()
}

/// The labels of the greyed entries.
pub(super) fn greyed(entries: &[Value]) -> Vec<String> {
    entries.iter().filter(|e| e["enabled"] == json!(false)).filter_map(|e| e["label"].as_str().map(String::from)).collect()
}

/// The issue's notation: rows joined by " · ", separators written " ― ".
pub(super) fn menu(spec: &str) -> Vec<Option<String>> {
    spec.split(" ― ")
        .enumerate()
        .flat_map(|(i, group)| (i > 0).then_some(None).into_iter().chain(group.split(" · ").map(|label| Some(label.to_owned()))))
        .collect()
}

fn list(labels: &str) -> Vec<String> {
    labels.split(" · ").map(String::from).collect()
}

#[test]
fn over_a_pixel_layer_the_menu_lists_the_reference_rows() {
    let mut h = harness(pixel_layer());
    let entries = right_click_entries(&mut h);
    assert_eq!(
        shown(&entries),
        menu(
            "Define Custom Shape… ― Blending Options… ― Make Selection… · New Guides From Shape · Fill Path… · Stroke Path… ― \
             Rasterize Layer · Rasterize Layer Style · Rasterize Vector Mask ― Free Transform ― Unite Shapes · Subtract Front Shape · \
             Unite Shapes at Overlap · Subtract Shapes at Overlap ― Copy Fill · Copy Complete Stroke ― Paste Fill · Paste Complete Stroke ― \
             Isolate Layers"
        )
    );
    assert_eq!(
        greyed(&entries),
        list(
            "Define Custom Shape… · Make Selection… · Fill Path… · Stroke Path… · Rasterize Layer · Rasterize Layer Style · \
             Rasterize Vector Mask · Unite Shapes · Subtract Front Shape · Unite Shapes at Overlap · Subtract Shapes at Overlap · \
             Copy Complete Stroke · Paste Complete Stroke"
        )
    );
}

/// Over a pixel layer with no path, Free Transform starts the box on the layer.
#[test]
fn free_transform_over_a_pixel_layer_starts_the_box_on_the_layer() {
    let mut app = pixel_layer();
    assert!(open_here(&mut app, Tool::Line, [10.0, 10.0]));
    pick(&mut app, "edit.freeTransform");
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert!(app.ui.transform.is_some(), "Free Transform started");
}
