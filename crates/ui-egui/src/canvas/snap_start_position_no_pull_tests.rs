//! #28344: the box a single layer's Move-tool drag started from marks an exact match with a smart guide, but never pulls
//! the layer: a move by a few pixels stays as it is.

use craft::behavior::Axis;
use craft::behavior::geometry::SnapLine;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::state::Tool;

/// Where B starts: left, top, right, bottom.
const START: [f64; 4] = [600.0, 400.0, 750.0, 520.0];

/// Drags B (at [`START`] in a 1000 x 800 document at 100 %, Snap on) by `by` with Smart Guides on or off: where its top
/// left corner ends, and the last move's lines.
fn drag(by: [f64; 2], smart_guides: bool) -> ([i32; 2], Vec<SnapLine>) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [700.0, 500.0];
    app.ui.views[0].clear_pending();
    app.run("layer.new.layer", json!({"name": "B"})).unwrap();
    app.run("select.rect", json!({"x": 600, "y": 400, "width": 150, "height": 120})).unwrap();
    app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = true;
    app.ui.view.show.smart_guides = smart_guides;
    let none = egui::Modifiers::NONE;
    let [x, y] = [675.0, 460.0];
    tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Move { x: x + 40.0, y: y + 40.0, pressure: 1.0 }, none);
    let last = tool_event_response(&mut app, ToolEvent::Move { x: x + by[0], y: y + by[1], pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Up { x: x + by[0], y: y + by[1] }, none);
    let st = app.session.active().unwrap();
    let b = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
    ([b.x0, b.y0], last.snapped)
}

fn line_at(lines: &[SnapLine], along: Axis, at: f64) -> bool {
    lines.iter().any(|l| l.along == along && (l.position - at).abs() < 1e-6)
}

#[test]
fn a_move_by_a_few_pixels_stays_and_draws_no_line() {
    for smart_guides in [true, false] {
        for dx in [2, -3, 5] {
            let (at, lines) = drag([f64::from(dx), -37.0], smart_guides);
            assert_eq!(at, [600 + dx, 363], "moved by {dx}, Smart Guides {smart_guides}");
            for x in [START[0], (START[0] + START[2]) / 2.0, START[2]] {
                assert!(!line_at(&lines, Axis::Y, x), "moved by {dx}: a line at {x}: {lines:?}");
            }
        }
    }
}

#[test]
fn an_edge_near_another_edge_or_the_centre_of_the_start_stays() {
    // B's top near its start's bottom (520) and centre (460), its left near its start's right (750).
    assert_eq!(drag([200.0, 124.0], true).0, [800, 524]);
    assert_eq!(drag([200.0, 64.0], true).0, [800, 464]);
    assert_eq!(drag([154.0, 200.0], true).0, [754, 600]);
}

#[test]
fn an_exact_match_draws_its_line_with_smart_guides_on() {
    for (by, along, position) in [([0.0, -37.0], Axis::Y, START[0]), ([200.0, 120.0], Axis::X, START[3]), ([150.0, 200.0], Axis::Y, START[2])] {
        let (at, lines) = drag(by, true);
        assert_eq!(at.map(f64::from), [START[0] + by[0], START[1] + by[1]]);
        assert!(line_at(&lines, along, position), "moved by {by:?}: no line at {position}: {lines:?}");
        assert!(!line_at(&drag(by, false).1, along, position), "moved by {by:?} with Smart Guides off");
    }
}

/// The layer lands on whole pixels, so a pointer between them (a zoomed view) still marks where the layer lands.
#[test]
fn a_pointer_between_pixels_marks_the_pixel_the_layer_lands_on() {
    let (at, lines) = drag([0.25, -37.0], true);
    assert_eq!(at, [600, 363]);
    assert!(line_at(&lines, Axis::Y, START[0]), "{lines:?}");
}

/// Zoomed to 1600 % the snap reaches less than half a pixel, so B can land on a line the canvas did not draw. C's left
/// edge is on B's start's left: its guide stands alone where it is drawn, and the start's line stays where it is not.
#[test]
fn a_start_line_stays_where_no_other_guide_is_drawn() {
    // 0.2 px is in the snap's reach, 0.47 px is not; both land B back on x 600.
    for (dx, c_draws) in [(0.2, true), (0.47, false)] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
        app.sync_views();
        app.ui.views[0].zoom = 16.0;
        app.ui.views[0].center = [605.0, 402.0];
        app.ui.views[0].clear_pending();
        for (name, [x, y, width, height]) in [("C", [600, 420, 6, 6]), ("B", [600, 400, 10, 8])] {
            app.run("layer.new.layer", json!({"name": name})).unwrap();
            app.run("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
            app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
        }
        app.run("select.deselect", json!({})).unwrap();
        app.ui.tool = Tool::Move;
        app.ui.tool_options.move_auto_select = false;
        app.ui.extras.snap = true;
        app.ui.view.show.smart_guides = true;
        let none = egui::Modifiers::NONE;
        let [x, y] = [605.0, 404.0];
        tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, none);
        tool_event(&mut app, ToolEvent::Move { x: x + 3.0, y: y - 3.0, pressure: 1.0 }, none);
        let last = tool_event_response(&mut app, ToolEvent::Move { x: x + dx, y: y - 5.0, pressure: 1.0 }, none);
        tool_event(&mut app, ToolEvent::Up { x: x + dx, y: y - 5.0 }, none);
        let st = app.session.active().unwrap();
        let b = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
        assert_eq!([b.x0, b.y0], [600, 395], "dx {dx}");
        let found: Vec<_> = last.snapped.iter().filter(|l| l.along == Axis::Y && (l.position - 600.0).abs() < 1e-6).collect();
        let [line] = found.as_slice() else { panic!("one line at 600, dx {dx}: {:?}", last.snapped) };
        // C's guide runs down to C; the start's ends with B's start box.
        let (from, to) = line.span.unwrap();
        assert_eq!(from, 395.0, "dx {dx}: {line:?}");
        assert!(if c_draws { to >= 420.0 } else { to == START[1] + 8.0 }, "dx {dx}: {line:?}");
    }
}
