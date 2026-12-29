//! #29026: a selection made while a shape layer is active brings the selection's task bar, through the real canvas. A
//! type layer keeps its own bar.

use craft::behavior::kurbo::Point;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A control only the shape bar has.
const SHAPE_BAR: &str = "Corner radius";
/// A control only the selection bar has.
const SELECTION_BAR: &str = "Invert selection";

/// A 400 x 300 document at 100 %, centred, with the layer `create` makes active.
fn harness(create: &str, params: Value) -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let layer = app.run(create, params).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.select", json!({"layer": layer})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.panels.context_task_bar = true;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [200.0, 150.0];
    v.clear_pending();
    h.run_steps(4);
    h
}

/// A 100 x 60 rectangle shape layer at the top right.
fn rectangle() -> AppHarness {
    harness("shape.create", json!({"kind": "rect", "rect": [250, 20, 100, 60], "fill": "#0000ff"}))
}

/// Selects 80 x 60 pixels at `x`,120 and lets the canvas settle.
fn select(h: &mut AppHarness, x: i32) {
    h.state_mut().run("select.rect", json!({"x": x, "y": 120, "width": 80, "height": 60})).unwrap();
    h.state_mut().sync_views();
    h.run_steps(4);
}

/// The bar's rect as `ui.inspect` reports it.
fn bar_rect(h: &mut AppHarness) -> [f32; 4] {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.inspect", json!({}));
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.inspect replies at once") };
    serde_json::from_value(reply["result"]["taskBar"]["rect"].clone()).expect("a task bar shows")
}

/// Whether the shape bar and the selection bar draw.
fn bars(h: &AppHarness) -> (bool, bool) {
    (h.query_by_label(SHAPE_BAR).is_some(), h.query_by_label(SELECTION_BAR).is_some())
}

#[test]
fn a_selection_brings_its_bar_over_a_rectangle_and_deselect_brings_the_shape_bar_back() {
    let mut h = rectangle();
    assert_eq!(bars(&h), (true, false), "the rectangle's bar shows first");
    let shape = bar_rect(&mut h);

    select(&mut h, 40);
    assert_eq!(bars(&h), (false, true), "only the selection bar draws");
    let rect = bar_rect(&mut h);
    let bottom_left = crate::canvas::testing::view(h.state()).unwrap().to_screen(Point::new(40.0, 180.0));
    assert!(rect[1] > bottom_left.y && rect[0] < shape[0], "under the selection, not the shape: {rect:?} vs {shape:?}");

    h.get_by_label("Deselect").click();
    h.run_steps(4);
    assert_eq!(bars(&h), (true, false), "after Deselect the shape bar is back");
    assert_eq!(bar_rect(&mut h), shape, "in its place under the shape");
}

#[test]
fn a_selection_off_the_canvas_leaves_the_shape_bar() {
    let mut h = rectangle();
    // Selected on the canvas, then moved past its edge: the selection bar has nothing to sit under.
    select(&mut h, 40);
    h.state_mut().run("select.transformSelection", json!({"dx": -200, "dy": 0})).unwrap();
    h.run_steps(4);
    assert!(h.state().session.active().unwrap().doc.selection.is_some(), "the selection is still there");
    assert_eq!(bars(&h), (true, false));
}

#[test]
fn a_type_layer_keeps_its_bar_with_a_selection() {
    let mut h = harness("type.create", json!({"text": "Type", "size": 32, "x": 200, "y": 60}));
    let before = bar_rect(&mut h);
    select(&mut h, 40);
    assert_eq!(bars(&h), (false, false), "no selection bar over a type layer");
    assert_eq!(bar_rect(&mut h), before, "the type bar stays");
}
