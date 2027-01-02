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
fn document() -> Box<PhotocraftApp> {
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
    app.ui.extras.snap = true;
    app.ui.view.show.smart_guides = true;
    app
}

/// Drags B from [`START`] so that its top left corner is at `to`, where it must end: the last move's lines.
fn drag(app: &mut PhotocraftApp, to: [i32; 2]) -> Vec<SnapLine> {
    let none = egui::Modifiers::NONE;
    let [x, y] = START.map(|v| f64::from(v) + 40.0);
    let by = [f64::from(to[0] - START[0]), f64::from(to[1] - START[1])];
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Move { x: x + by[0] / 2.0, y: y + by[1] / 2.0 + 30.0, pressure: 1.0 }, none);
    let last = tool_event_response(app, ToolEvent::Move { x: x + by[0], y: y + by[1], pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Up { x: x + by[0], y: y + by[1] }, none);
    let st = app.session.active().unwrap();
    let b = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
    assert_eq!([b.x0, b.y0], to, "B stays where it is dropped");
    last.snapped
}

/// A guide: the axis it runs along, where it is, and its two ends.
type Guide = (Axis, f64, (f64, f64));

/// B's 150 x 120 box dragged to each place, with the guides that must be drawn there, each once and over exactly its span.
/// Snap off draws them through the same code (`snap_start_position_snap_off_tests`).
#[test]
fn a_guide_ends_at_a_centre_that_meets_it_and_at_the_far_side_of_an_edge() {
    let cases: [([i32; 2], &[Guide]); 11] = [
        // B's top on the start's centre (675, 460), and B's centre on the start's bottom, left of the start and right of it.
        ([488, 460], &[(Axis::X, 460.0, (488.0, 675.0)), (Axis::X, 520.0, (563.0, 750.0))]),
        ([675, 460], &[(Axis::X, 460.0, (675.0, 825.0))]),
        // The other axis, above the start.
        ([525, 300], &[(Axis::Y, 675.0, (300.0, 460.0)), (Axis::Y, 600.0, (360.0, 520.0))]),
        // The edge reaches past the centre: B's, to the right and to the left, then the start's.
        ([620, 460], &[(Axis::X, 460.0, (675.0, 770.0))]),
        ([530, 460], &[(Axis::X, 460.0, (530.0, 675.0))]),
        ([625, 460], &[(Axis::X, 520.0, (600.0, 700.0))]),
        // Level along the line: the edge keeps both sides.
        ([600, 460], &[(Axis::X, 520.0, (600.0, 750.0))]),
        // Centre on centre, where the boxes overlap; edge on edge.
        ([667, 400], &[(Axis::X, 460.0, (675.0, 742.0))]),
        ([560, 520], &[(Axis::X, 520.0, (560.0, 750.0))]),
        // Not measured, so it keeps its length: across all of C, though C's centre is what B's top meets.
        ([488, 150], &[(Axis::X, 150.0, (100.0, 638.0))]),
        // Back at the start both centres are one point; the line keeps its length instead of vanishing.
        (START, &[(Axis::X, 460.0, (600.0, 750.0))]),
    ];
    let mut app = document();
    for (to, guides) in cases {
        let lines = drag(&mut app, to);
        for &(along, at, span) in guides {
            let found: Vec<_> = lines.iter().filter(|l| l.along == along && (l.position - at).abs() < 1e-6).collect();
            let [line] = found.as_slice() else { panic!("B at {to:?}: one line at {at}: {lines:?}") };
            let (from, end) = line.span.unwrap();
            assert!((from - span.0).abs() < 1e-6 && (end - span.1).abs() < 1e-6, "B at {to:?}: {line:?}, not {span:?}");
        }
        // Back at the start nothing moved, so there is nothing to undo.
        if to != START {
            app.run("edit.undo", json!({})).unwrap();
        }
    }
}
