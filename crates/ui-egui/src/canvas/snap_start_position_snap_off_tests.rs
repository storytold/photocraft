//! #28343: with View > Snap off and Smart Guides on, a single layer dragged with the Move tool still draws the smart guides
//! of an exact match with the box it started from, and nothing pulls it there.

use craft::behavior::Axis;
use craft::behavior::geometry::SnapLine;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::state::Tool;

/// The box B starts from: left, top, right, bottom.
const START: [i32; 4] = [600, 400, 750, 520];
/// A start box whose top is off the canvas's centre line, so its bottom can meet it alone.
const LOW: [i32; 4] = [600, 500, 750, 580];

/// A 1000 x 800 document at 100 % with the active layer B at `rect`, the Move tool without Auto-Select, Smart Guides on.
fn document(rect: [i32; 4], snap: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [500.0, 500.0];
    app.ui.views[0].clear_pending();
    let [x0, y0, x1, y1] = rect;
    app.run("layer.new.layer", json!({"name": "B"})).unwrap();
    app.run("select.rect", json!({"x": x0, "y": y0, "width": x1 - x0, "height": y1 - y0})).unwrap();
    app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = snap;
    app.ui.view.show.smart_guides = true;
    app
}

/// Drags the active layer from `x`, `y` over the distance `by`: the last move's lines.
fn drag_by(app: &mut PhotocraftApp, [x, y]: [f64; 2], by: [f64; 2]) -> Vec<SnapLine> {
    let none = egui::Modifiers::NONE;
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Move { x: x + by[0] / 2.0, y: y + by[1] / 2.0 + 30.0, pressure: 1.0 }, none);
    let last = tool_event_response(app, ToolEvent::Move { x: x + by[0], y: y + by[1], pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Up { x: x + by[0], y: y + by[1] }, none);
    last.snapped
}

/// Drags B from `rect` so that its top left corner is at `to`, and takes the drag back: the last move's lines. B must end
/// exactly there.
fn drag(app: &mut PhotocraftApp, rect: [i32; 4], to: [i32; 2]) -> Vec<SnapLine> {
    let from = [f64::from(rect[0]) + 50.0, f64::from(rect[1]) + 40.0];
    let lines = drag_by(app, from, [f64::from(to[0] - rect[0]), f64::from(to[1] - rect[1])]);
    let st = app.session.active().unwrap();
    let b = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
    assert_eq!([b.x0, b.y0], to, "B stays where it is dropped");
    app.run("edit.undo", json!({})).unwrap();
    lines
}

/// The span of the line along `along` at `at`.
fn span(lines: &[SnapLine], along: Axis, at: i32) -> Option<(f64, f64)> {
    lines.iter().find(|l| l.along == along && (l.position - f64::from(at)).abs() < 1e-6).and_then(|l| l.span)
}

#[test]
fn an_exact_match_draws_its_lines_and_one_pixel_off_none() {
    let mut app = document(LOW, false);
    let lines = drag(&mut app, LOW, [667, 500]);
    assert_eq!(span(&lines, Axis::X, 540), Some((675.0, 742.0)), "centre to centre (#17238): {lines:?}");
    assert_eq!(span(&lines, Axis::X, 580), Some((600.0, 817.0)), "bottom to bottom: {lines:?}");
    let lines = drag(&mut app, LOW, [560, 540]);
    assert_eq!(span(&lines, Axis::X, 540), Some((560.0, 675.0)), "top on the start's centre (#28345): {lines:?}");
    assert_eq!(span(&lines, Axis::X, 580), Some((635.0, 750.0)), "centre on the start's bottom: {lines:?}");
    let lines = drag(&mut app, LOW, [750, 537]);
    assert!(span(&lines, Axis::Y, 750).is_some(), "left on the start's right: {lines:?}");
    // With Snap on this one pairing draws no line (#25408).
    let lines = drag(&mut app, LOW, [150, 420]);
    assert_eq!(span(&lines, Axis::X, 500), Some((150.0, 750.0)), "bottom on the start's top: {lines:?}");
    for to in [[667, 499], [667, 501], [749, 537], [751, 537]] {
        let lines = drag(&mut app, LOW, to);
        assert!(lines.is_empty(), "B at {to:?}: {lines:?}");
    }
}

/// Not measured with Snap off, so these draw no start position line.
#[test]
fn a_mask_or_another_zoom_draws_none() {
    let mut app = document(START, false);
    let zoom = |app: &mut PhotocraftApp, zoom: f32| {
        app.ui.views[0].zoom = zoom;
        app.ui.views[0].clear_pending();
    };
    zoom(&mut app, 0.5);
    let lines = drag(&mut app, START, [667, 400]);
    assert_eq!(span(&lines, Axis::X, 520), None, "zoom: {lines:?}");
    zoom(&mut app, 1.0);
    let lines = drag(&mut app, START, [667, 400]);
    assert!(span(&lines, Axis::X, 520).is_some(), "neither: {lines:?}");
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    let lines = drag(&mut app, START, [667, 400]);
    assert_eq!(span(&lines, Axis::X, 520), None, "mask: {lines:?}");
}

/// Type is not measured with Snap off either. With Snap on the same drag draws its start position lines.
#[test]
fn type_draws_none_with_snap_off() {
    let left = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        crate::snap_ui::snapping_rect(&st.doc, st.active_layer.unwrap()).unwrap()[0]
    };
    let mut app = document(START, true);
    for params in [
        json!({"x": 400, "y": 560, "text": "Hxg", "font": "Inter", "size": 40}),
        json!({"box": [400, 560, 150, 60], "text": "Hxg", "font": "Inter", "size": 40}),
    ] {
        app.run("type.create", params.clone()).unwrap();
        for snap in [true, false] {
            app.ui.extras.snap = snap;
            let before = left(&app);
            let lines = drag_by(&mut app, [410.0, 570.0], [67.0, 0.0]);
            assert!(left(&app) > before, "{params}, snap {snap}: the type moved");
            assert_eq!(lines.iter().any(|l| l.along == Axis::X), snap, "{params}, snap {snap}: {lines:?}");
            app.run("edit.undo", json!({})).unwrap();
        }
        app.run("layer.delete", json!({})).unwrap();
    }
}

/// Point type draws only some of the lines its box lines up with, so a start position line gives way to another layer's
/// only where that one is drawn. A layer level with the type here gets its centre line alone.
#[test]
fn point_type_keeps_the_start_lines_another_layer_does_not_draw() {
    let mut app = document(START, true);
    app.run("type.create", json!({"x": 400, "y": 560, "text": "Hxg", "font": "Inter", "size": 40})).unwrap();
    let st = app.session.active().unwrap();
    let [_, top, _, bottom] = crate::snap_ui::snapping_rect(&st.doc, st.active_layer.unwrap()).unwrap().map(|v| v as i32);
    let type_layer = st.active_layer.unwrap().0;
    app.run("layer.new.layer", json!({"name": "level"})).unwrap();
    app.run("select.rect", json!({"x": 800, "y": top, "width": 50, "height": bottom - top})).unwrap();
    app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.select", json!({"layer": type_layer})).unwrap();
    let lines = drag_by(&mut app, [410.0, 550.0], [67.0, 0.0]);
    for y in [top, bottom] {
        assert!(span(&lines, Axis::X, y).is_some(), "start line at {y}: {lines:?}");
    }
    let centre = f64::from(top + bottom) / 2.0;
    assert_eq!(lines.iter().filter(|l| l.along == Axis::X && (l.position - centre).abs() < 1e-6).count(), 1, "the other layer's alone: {lines:?}");
}
