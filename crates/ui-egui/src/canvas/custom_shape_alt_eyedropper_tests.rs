//! #13467: with the Custom Shape tool, Alt held at the press (no shape layer active) picks the colour under the pointer,
//! as with the other shape tools (`rectangle_alt_eyedropper_tests`). With a shape layer active, outside Shape mode and
//! with Ctrl held, Alt at the press does not sample.

use craft::draw::ui::VectorMode;
use craft::keymap::Mods;
use egui::Modifiers;
use photocraft_doc::{LayerContent, vector::PathOp};
use serde_json::json;

use super::shape_alt_samples;
use crate::PhotocraftApp;
use crate::canvas::testing::click;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// 800 × 600, white Background, a red (220,30,30) pixel layer at 100,100 to 300,250 (active),
/// black foreground, the Custom Shape tool in Shape mode.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 150})).unwrap();
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    app.ui.tool = Tool::CustomShape;
    app.ui.tool_options.shape_mode = VectorMode::Shape;
    app.sync_views();
    app
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

fn foreground(app: &PhotocraftApp) -> [u8; 3] {
    let c = app.session.tools.foreground;
    [0, 1, 2].map(|i| (c[i] * 255.0).round() as u8)
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], press: Modifiers, rest: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, press);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, rest);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, rest);
}

#[test]
fn alt_drag_with_subtract_selected_edits_the_active_shape_without_sampling() {
    let mut app = app();
    app.run("shape.create", json!({"rect": [100, 100, 200, 150], "fill": "#3270c0", "stroke": null})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    click(&mut app, [200.0, 175.0], Modifiers::ALT);
    assert_eq!(foreground(&app), [0, 0, 0], "an active shape prevents sampling");
    app.ui.tool_options.shape_path_op = "subtract".into();
    let count = layers(&app);
    drag(&mut app, [150.0, 125.0], [250.0, 225.0], Modifiers::ALT, Modifiers::ALT);
    assert_eq!(foreground(&app), [0, 0, 0], "nothing sampled");
    assert_eq!(layers(&app), count, "the component was added to the active shape layer");
    let st = app.session.active().unwrap();
    let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a shape layer") };
    assert!(shape.path.subpaths.iter().any(|subpath| subpath.op == PathOp::Subtract), "Subtract adds a component to the active shape");
}

#[test]
fn path_and_pixels_mode_and_ctrl_alt_do_not_sample() {
    let mut app = app();
    const ALT: Mods = Mods { alt: true, ..Mods::NONE };
    for mode in [VectorMode::Path, VectorMode::Pixels] {
        app.ui.tool_options.shape_mode = mode;
        assert!(!shape_alt_samples(&mut app, ALT, 200.0, 175.0), "{mode:?} mode keeps drawing");
    }
    app.ui.tool_options.shape_mode = VectorMode::Shape;
    assert!(!shape_alt_samples(&mut app, Mods { ctrl: true, ..ALT }, 200.0, 175.0), "Ctrl+Alt does not sample");
    assert!(!shape_alt_samples(&mut app, Mods::NONE, 200.0, 175.0));
}
