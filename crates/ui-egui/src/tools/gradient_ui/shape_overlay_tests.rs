use egui::Modifiers;
use photocraft_doc::{Fill, LayerContent, ShapeLayer};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::{move_to, press, release};
use crate::state::Tool;

/// A 200×120 document with the Gradient tool and one shape layer, made with `fill` and `stroke`.
fn app_with_shape(fill: Value, stroke: Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.run("shape.create", json!({"rect": [40, 20, 120, 80], "fill": fill, "stroke": stroke})).unwrap();
    app.ui.tool = Tool::Gradient;
    app.sync_views();
    app
}

fn shape(app: &PhotocraftApp) -> ShapeLayer {
    let st = app.session.active().unwrap();
    let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("expected a shape layer") };
    shape.clone()
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// The end handle of `paint` laid out over the shape's bounds (Align with layer).
fn end_handle(paint: &Fill, sh: &ShapeLayer) -> [f32; 2] {
    let (x0, y0, x1, y1) = sh.path.control_bounds().unwrap();
    photocraft_compose::gradient_fill::fill_handles_in(paint, [x0 as f32, y0 as f32, x1 as f32, y1 as f32]).unwrap().1
}

fn gradient() -> Value {
    json!({"gradient": {"stops": [[0.0, "#2244aa"], [1.0, "#ffffff"]], "angle": 90.0}})
}

/// Drags `from` to `to` with the left button.
fn drag(app: &mut PhotocraftApp, from: [f32; 2], to: [f32; 2]) {
    let m = Modifiers::NONE;
    press(app, at(from), m);
    move_to(app, at([(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0]), m);
    move_to(app, at(to), m);
}

fn at(p: [f32; 2]) -> [f64; 2] {
    [f64::from(p[0]), f64::from(p[1])]
}

/// With the Gradient tool, a drag of the end handle of a shape's gradient fill moves that handle: the picture shows it
/// before release, and the release is one edit of the shape (no Gradient Fill layer is made).
#[test]
fn a_shape_fill_gradient_end_handle_drag_is_one_shape_edit() {
    let mut app = app_with_shape(gradient(), Value::Null);
    let before = (past(&app), layers(&app), shape(&app));
    let end = end_handle(before.2.fill.as_ref().unwrap(), &before.2);
    let to = [end[0] + 30.0, end[1] + 10.0];
    drag(&mut app, end, to);
    assert!(app.gradient.preview.is_some(), "the picture shows the proposed gradient before release");
    assert_eq!(past(&app), before.0, "the drag runs no command before release");
    release(&mut app, at(to), Modifiers::NONE);
    let after = shape(&app);
    assert_eq!(past(&app), before.0 + 1, "one edit");
    assert_eq!(layers(&app), before.1, "no Gradient Fill layer is made");
    let moved = end_handle(after.fill.as_ref().unwrap(), &after);
    assert!((moved[0] - to[0]).hypot(moved[1] - to[1]) < 1.0, "the end handle follows the pointer: {moved:?} for {to:?}");
}

/// A shape whose stroke alone is a gradient shows that gradient's handles, and a drag edits the stroke, not the fill.
#[test]
fn a_shape_stroke_gradient_end_handle_drag_edits_the_stroke() {
    let stroke = json!({"width": 6.0, "color": gradient()});
    let mut app = app_with_shape(json!([1.0, 0.0, 0.0, 1.0]), stroke);
    let before = shape(&app);
    let end = end_handle(&before.stroke.as_ref().unwrap().paint, &before);
    let to = [end[0] - 20.0, end[1] + 15.0];
    drag(&mut app, end, to);
    release(&mut app, at(to), Modifiers::NONE);
    let after = shape(&app);
    assert_eq!(after.fill, before.fill, "the fill is kept");
    let moved = end_handle(&after.stroke.as_ref().unwrap().paint, &after);
    assert!((moved[0] - to[0]).hypot(moved[1] - to[1]) < 1.0, "the stroke's end handle follows the pointer: {moved:?} for {to:?}");
}

/// The chip's popover closes on the press that grabs a handle: once its Gradient tab was open for the active shape, the
/// handles stay with the shape tool after the popover is gone, and a drag of the end handle turns the gradient there.
#[test]
fn the_handles_outlast_the_gradient_tab_and_turn_the_gradient() {
    let mut app = app_with_shape(gradient(), Value::Null);
    app.ui.tool = Tool::Rectangle;
    let layer = app.session.active().unwrap().active_layer;
    super::shape_overlay::tab_shown(&mut app, crate::shape_fill_ui::Paint::Fill, layer);
    for _ in 0..5 {
        crate::canvas::testing::frame(&mut app);
    }
    let before = (past(&app), layers(&app), shape(&app));
    let end = end_handle(before.2.fill.as_ref().unwrap(), &before.2);
    let to = [end[0] + 25.0, end[1] - 10.0];
    drag(&mut app, end, to);
    release(&mut app, at(to), Modifiers::NONE);
    let after = shape(&app);
    assert_eq!((past(&app), layers(&app)), (before.0 + 1, before.1), "one edit of the shape, no new shape drawn");
    let (Some(Fill::Gradient { angle: a0, .. }), Some(Fill::Gradient { angle: a1, .. })) = (&before.2.fill, &after.fill) else {
        panic!("the fill stays a gradient")
    };
    assert!((a1 - a0).abs() > 1.0, "the drag turns the gradient: {a0} -> {a1}");
    let moved = end_handle(after.fill.as_ref().unwrap(), &after);
    assert!((moved[0] - to[0]).hypot(moved[1] - to[1]) < 1.0, "the end handle follows the pointer: {moved:?} for {to:?}");
}
