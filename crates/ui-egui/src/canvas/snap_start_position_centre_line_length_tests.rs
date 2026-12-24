//! #28345, #17238: a smart guide between a dragged layer and the place it started from ends at the centre of a box that
//! meets the line with its centre, and at the far side of one that meets it with an edge.

use craft::behavior::Axis;
use craft::behavior::geometry::SnapLine;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::state::Tool;

/// Where B starts: 600,400 to 750,520, its centre at 675,460.
const START: [i32; 2] = [600, 400];

/// A 1000 x 800 document at 100 % with C 100,100 to 200,200 and the active layer B at [`START`], the Move tool without
/// Auto-Select, Smart Guides on.
fn document(snap: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [500.0, 400.0];
    app.ui.views[0].clear_pending();
    for (name, [x, y, width, height]) in [("C", [100, 100, 100, 100]), ("B", [START[0], START[1], 150, 120])] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        app.run("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
        app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = snap;
    app.ui.view.show.smart_guides = true;
    app
}

/// Drags B so that its top left corner is at `to`: the last move's lines. B must end exactly there.
fn drag(snap: bool, to: [i32; 2]) -> Vec<SnapLine> {
    let mut app = document(snap);
    let none = egui::Modifiers::NONE;
    let [x, y] = START.map(|v| f64::from(v) + 40.0);
    let by = [f64::from(to[0] - START[0]), f64::from(to[1] - START[1])];
    tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Move { x: x + by[0] / 2.0, y: y + by[1] / 2.0 + 30.0, pressure: 1.0 }, none);
    let last = tool_event_response(&mut app, ToolEvent::Move { x: x + by[0], y: y + by[1], pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Up { x: x + by[0], y: y + by[1] }, none);
    let st = app.session.active().unwrap();
    let b = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
    assert_eq!([b.x0, b.y0], to, "B stays where it is dropped");
    last.snapped
}

/// With Snap on and off, B dragged to `to` draws the line along `along` at `at` over exactly `span`.
#[track_caller]
fn assert_line(to: [i32; 2], along: Axis, at: f64, span: (f64, f64)) {
    for snap in [true, false] {
        let lines = drag(snap, to);
        let found: Vec<_> = lines.iter().filter(|l| l.along == along && (l.position - at).abs() < 1e-6).collect();
        let [line] = found.as_slice() else { panic!("one line at {at}, snap {snap}: {lines:?}") };
        let (from, end) = line.span.unwrap();
        assert!((from - span.0).abs() < 1e-6 && (end - span.1).abs() < 1e-6, "snap {snap}: {line:?}, not {span:?}");
    }
}

#[test]
fn an_edge_on_the_starts_centre_ends_the_line_at_that_centre() {
    // B's top on y 460, left and right of the start's centre x 675; then its bottom.
    assert_line([488, 460], Axis::X, 460.0, (488.0, 675.0));
    assert_line([675, 460], Axis::X, 460.0, (675.0, 825.0));
    assert_line([488, 340], Axis::X, 460.0, (488.0, 675.0));
    // B's left and right on x 675, above the start's centre y 460.
    assert_line([675, 300], Axis::Y, 675.0, (300.0, 460.0));
    assert_line([525, 300], Axis::Y, 675.0, (300.0, 460.0));
    // The edge reaches past the centre.
    assert_line([620, 460], Axis::X, 460.0, (675.0, 770.0));
    assert_line([530, 460], Axis::X, 460.0, (530.0, 675.0));
    assert_line([525, 420], Axis::Y, 675.0, (460.0, 540.0));
}

#[test]
fn the_centre_on_a_start_edge_ends_the_line_at_the_layers_centre() {
    assert_line([488, 460], Axis::X, 520.0, (563.0, 750.0));
    assert_line([525, 300], Axis::Y, 600.0, (360.0, 520.0));
    // The edge reaches past the centre.
    assert_line([625, 460], Axis::X, 520.0, (600.0, 700.0));
    assert_line([525, 420], Axis::Y, 600.0, (400.0, 480.0));
    // Level along the line: the edge keeps both sides.
    assert_line([600, 460], Axis::X, 520.0, (600.0, 750.0));
}

#[test]
fn the_centre_on_the_starts_centre_runs_between_the_two_where_the_boxes_overlap() {
    assert_line([667, 400], Axis::X, 460.0, (675.0, 742.0));
    assert_line([533, 400], Axis::X, 460.0, (608.0, 675.0));
    assert_line([600, 437], Axis::Y, 675.0, (460.0, 497.0));
    assert_line([600, 363], Axis::Y, 675.0, (423.0, 460.0));
}

#[test]
fn an_edge_on_a_start_edge_spans_both_boxes() {
    assert_line([560, 520], Axis::X, 520.0, (560.0, 750.0));
    assert_line([750, 437], Axis::Y, 750.0, (400.0, 557.0));
}

/// Not measured, so it keeps its length: across all of C, though C's centre is what B's top meets.
#[test]
fn an_edge_on_another_layers_centre_still_spans_both_layers() {
    assert_line([488, 150], Axis::X, 150.0, (100.0, 638.0));
}

/// Back at the start both centres are one point; the line keeps its length instead of vanishing.
#[test]
fn a_drag_back_to_the_start_keeps_the_centre_lines() {
    assert_line(START, Axis::X, 460.0, (600.0, 750.0));
    assert_line(START, Axis::Y, 675.0, (400.0, 520.0));
}
