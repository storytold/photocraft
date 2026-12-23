//! #11730: ⇧ while dragging a Color Sampler point keeps it on its dominant axis: a mostly
//! horizontal drag keeps the point's row, a mostly vertical one its column, for an existing point
//! and for a new one. Without ⇧ the drag is free, and a ⇧-drag that ends off the document does
//! what an unconstrained one does there.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::ToolEvent;
use crate::state::Tool;

const NONE: Modifiers = Modifiers::NONE;
const SHIFT: Modifiers = Modifiers::SHIFT;

/// An 800 × 600 document with the Color Sampler tool.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.ui.tool = Tool::ColorSampler;
    app
}

/// A drag from `from` by `by`, in four moves, with `m` held throughout.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], by: [f64; 2], m: Modifiers) {
    crate::canvas::tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
    for k in 1..=4 {
        let t = f64::from(k) / 4.0;
        crate::canvas::tool_event(app, ToolEvent::Move { x: from[0] + by[0] * t, y: from[1] + by[1] * t, pressure: 1.0 }, m);
    }
    crate::canvas::tool_event(app, ToolEvent::Up { x: from[0] + by[0], y: from[1] + by[1] }, m);
}

fn samplers(app: &PhotocraftApp) -> Vec<[f64; 2]> {
    app.session.active().unwrap().color_samplers.clone()
}

#[test]
fn shift_keeps_an_existing_point_on_its_row_then_its_column() {
    let mut app = app();
    app.run("view.colorSamplers.add", json!({"x": 279.5, "y": 189.5})).unwrap();
    drag(&mut app, [279.5, 189.5], [100.0, 10.0], SHIFT);
    assert_eq!(samplers(&app), vec![[379.5, 189.5]], "+100,+10: horizontal");
    drag(&mut app, [379.5, 189.5], [10.0, 100.0], SHIFT);
    assert_eq!(samplers(&app), vec![[379.5, 289.5]], "+10,+100: vertical");
}

#[test]
fn shift_constrains_a_new_point_from_the_press() {
    let mut app = app();
    drag(&mut app, [279.5, 189.5], [100.0, 10.0], SHIFT);
    assert_eq!(samplers(&app), vec![[379.5, 189.5]]);
    drag(&mut app, [500.5, 100.5], [10.0, 100.0], SHIFT);
    assert_eq!(samplers(&app)[1], [500.5, 200.5]);
}

#[test]
fn the_marker_follows_the_constrained_point_while_dragging() {
    let mut app = app();
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 279.5, y: 189.5, pressure: 1.0 }, SHIFT);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 379.5, y: 199.5, pressure: 1.0 }, SHIFT);
    // The point goes through the screen position (f32), so it matches to a hair, not bit for bit.
    let [x, y] = super::canvas::carried_sampler(&app).expect("a point is being carried");
    assert!((x - 379.5).abs() < 1e-3 && (y - 189.5).abs() < 1e-3, "carried at {x},{y}");
}

#[test]
fn without_shift_the_drag_is_free() {
    let mut app = app();
    app.run("view.colorSamplers.add", json!({"x": 279.5, "y": 189.5})).unwrap();
    drag(&mut app, [279.5, 189.5], [100.0, 10.0], NONE);
    assert_eq!(samplers(&app), vec![[379.5, 199.5]]);
}

/// #23965: a sideways Shift drag whose pointer drifts past the bottom edge keeps the point on its
/// row inside the document; the release decides by the constrained point the marker showed, so the
/// point moves instead of being deleted.
#[test]
fn a_shift_drag_past_the_edge_keeps_the_point_on_its_row() {
    let mut app = app();
    app.run("view.colorSamplers.add", json!({"x": 279.5, "y": 590.5})).unwrap();
    drag(&mut app, [279.5, 590.5], [100.0, 20.0], SHIFT);
    assert_eq!(samplers(&app), vec![[379.5, 590.5]], "the constrained point lands, the point survives");
}

/// #23965: while the pointer is past the edge, the carried marker still sits on the constrained
/// row, not at the raw pointer.
#[test]
fn the_marker_stays_on_the_row_while_the_pointer_is_past_the_edge() {
    let mut app = app();
    app.run("view.colorSamplers.add", json!({"x": 279.5, "y": 590.5})).unwrap();
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 279.5, y: 590.5, pressure: 1.0 }, SHIFT);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 379.5, y: 620.5, pressure: 1.0 }, SHIFT);
    let [x, y] = super::canvas::carried_sampler(&app).expect("a point is being carried");
    assert!((x - 379.5).abs() < 1e-3 && (y - 590.5).abs() < 1e-3, "carried at {x},{y}");
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 379.5, y: 620.5 }, SHIFT);
    assert_eq!(samplers(&app), vec![[379.5, 590.5]]);
}

#[test]
fn a_shift_drag_off_the_document_removes_the_point_as_before() {
    let mut app = app();
    app.run("view.colorSamplers.add", json!({"x": 279.5, "y": 189.5})).unwrap();
    drag(&mut app, [279.5, 189.5], [700.0, 10.0], SHIFT);
    assert!(samplers(&app).is_empty(), "dragged off the document: deleted");
    // A new point dragged off the document places none.
    drag(&mut app, [100.5, 100.5], [-300.0, 5.0], SHIFT);
    assert!(samplers(&app).is_empty());
}

/// autocraft-bot on #14678: the constrained row or column goes through the screen position (f32) and back, so
/// at a zoom where that round trip is not exact the point must still land on the same pixel row or column.
#[test]
fn shift_keeps_the_row_and_the_column_at_zoom_levels_that_do_not_round_trip() {
    for zoom in [0.667, 0.7, 0.75, 1.3, 1.5] {
        let mut app = app();
        app.sync_views();
        app.ui.views[0].zoom = zoom;
        app.ui.views[0].center = [400.0, 300.0];
        app.ui.views[0].clear_pending();
        app.run("view.colorSamplers.add", json!({"x": 279.5, "y": 189.5})).unwrap();
        drag(&mut app, [279.5, 189.5], [100.0, 10.0], SHIFT);
        assert_eq!(samplers(&app), vec![[379.5, 189.5]], "zoom {zoom}: +100,+10 keeps the row");
        drag(&mut app, [379.5, 189.5], [10.0, 100.0], SHIFT);
        assert_eq!(samplers(&app), vec![[379.5, 289.5]], "zoom {zoom}: +10,+100 keeps the column");
    }
}

/// CodeRabbit on #14678: an equal-distance diagonal stays free with Shift, so the carried marker sits where it
/// would without Shift, not on the centre of the pixel.
#[test]
fn an_equal_distance_diagonal_keeps_the_marker_where_the_pointer_is() {
    let mut carried = Vec::new();
    for shift in [SHIFT, NONE] {
        let mut app = app();
        // At 100% the screen round trip is exact, so the two distances stay exactly equal.
        app.sync_views();
        app.ui.views[0].zoom = 1.0;
        app.ui.views[0].center = [400.0, 300.0];
        app.ui.views[0].clear_pending();
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 100.25, y: 100.25, pressure: 1.0 }, shift);
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 120.25, y: 120.25, pressure: 1.0 }, shift);
        carried.push(super::canvas::carried_sampler(&app).expect("a point is being carried"));
    }
    let (with, without) = (carried[0], carried[1]);
    assert!((with[0] - without[0]).abs() < 1e-3 && (with[1] - without[1]).abs() < 1e-3, "{with:?} vs {without:?}");
}
