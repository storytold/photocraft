//! #28348: an artboard dragged with the Move tool lines up with the rectangle it started from, with View > Snap on or off.
//! The start boxes of its layers are no targets, and the start position does not pull.

use craft::behavior::Axis;
use craft::behavior::geometry::SnapLine;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::state::Tool;

/// The board's start rectangle, clear of the canvas's edges and centre lines: left, top, right, bottom.
const START: [i32; 4] = [150, 100, 550, 420];
/// Its layer's box, whose edges and centre are on none of the board's lines.
const LAYER: [i32; 4] = [200, 160, 320, 230];

/// [`document_at`] with the board at [`START`].
fn document(snap: bool) -> Box<PhotocraftApp> {
    document_at(START, snap)
}

/// A 1000 x 800 document at 100 % with the selected board at `start` holding a layer at [`LAYER`], the Move tool
/// without Auto-Select, Smart Guides on.
fn document_at(start: [i32; 4], snap: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800, "background": "transparent"})).unwrap();
    let size = |[x0, y0, x1, y1]: [i32; 4]| [x0, y0, x1 - x0, y1 - y0];
    let board = app.run("layer.new.artboard", json!({"rect": size(start)})).unwrap()["layer"].clone();
    let layer = app.run("layer.new.layer", json!({"name": "P"})).unwrap()["layer"].clone();
    app.run("layer.moveTo", json!({"layer": layer, "target": board, "position": "into"})).unwrap();
    let [x, y, width, height] = size(LAYER);
    app.run("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
    app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.select", json!({"layer": board})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [500.0, 400.0];
    app.ui.views[0].clear_pending();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = snap;
    app.ui.view.show.smart_guides = true;
    app
}

/// [`drag_from`] of a board at [`START`].
fn drag_only(app: &mut PhotocraftApp, by: [i32; 2]) -> Vec<SnapLine> {
    drag_from(app, START, by)
}

/// Drags the selection by the empty area of the board at `start`: the last move's lines.
fn drag_from(app: &mut PhotocraftApp, start: [i32; 4], by: [i32; 2]) -> Vec<SnapLine> {
    let none = egui::Modifiers::NONE;
    let [x, y] = [f64::from(start[2]) - 60.0, f64::from(start[3]) - 40.0];
    let [dx, dy] = by.map(f64::from);
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Move { x: x + dx / 2.0, y: y + dy / 2.0 + 30.0, pressure: 1.0 }, none);
    let last = tool_event_response(app, ToolEvent::Move { x: x + dx, y: y + dy, pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Up { x: x + dx, y: y + dy }, none);
    last.snapped
}

/// [`drag_only`] of the board alone, which must end exactly `by` from its start.
fn drag(app: &mut PhotocraftApp, by: [i32; 2]) -> Vec<SnapLine> {
    let lines = drag_only(app, by);
    let st = app.session.active().unwrap();
    let r = st.doc.layer(st.active_layer.unwrap()).unwrap().artboard().unwrap().rect;
    assert_eq!([r.x0, r.y0, r.x1, r.y1], [START[0] + by[0], START[1] + by[1], START[2] + by[0], START[3] + by[1]], "nothing pulls");
    lines
}

/// The span of the line along `along` at `at`.
fn span(lines: &[SnapLine], along: Axis, at: i32) -> Option<(f64, f64)> {
    lines.iter().find(|l| l.along == along && (l.position - f64::from(at)).abs() < 1e-6).and_then(|l| l.span)
}

/// The board and its start overlap, so the centre line shows that it runs between the two centres.
#[test]
fn a_straight_drag_draws_both_edges_and_the_centre_to_the_start() {
    for snap in [true, false] {
        let lines = drag(&mut document(snap), [0, 37]);
        assert_eq!(span(&lines, Axis::Y, 150), Some((100.0, 457.0)), "snap {snap}: {lines:?}");
        assert_eq!(span(&lines, Axis::Y, 550), Some((100.0, 457.0)), "snap {snap}: {lines:?}");
        assert_eq!(span(&lines, Axis::Y, 350), Some((260.0, 297.0)), "snap {snap}: {lines:?}");
        let lines = drag(&mut document(snap), [43, 0]);
        assert_eq!(span(&lines, Axis::X, 260), Some((350.0, 393.0)), "snap {snap}: {lines:?}");
    }
}

/// With Snap on the canvas edge is a target at the board's left too, but its line is not painted: the start's must be there.
#[test]
fn a_board_on_the_canvas_edge_draws_both_edges() {
    let start = [0, 0, 400, 400];
    for snap in [true, false] {
        let lines = drag_from(&mut document_at(start, snap), start, [0, 37]);
        for (x, length) in [(0.0, (0.0, 437.0)), (400.0, (0.0, 437.0)), (200.0, (200.0, 237.0))] {
            let painted = lines.iter().any(|l| l.kind.is_smart() && l.along == Axis::Y && (l.position - x).abs() < 1e-6 && l.span == Some(length));
            assert!(painted, "x {x}, snap {snap}: {lines:?}");
        }
    }
}

#[test]
fn the_layers_start_boxes_draw_nothing_and_do_not_pull() {
    for snap in [true, false] {
        // The board's top on the top its layer had, and its left on the layer's left.
        for by in [[13, LAYER[1] - START[1]], [LAYER[0] - START[0], 17]] {
            let lines = drag(&mut document(snap), by);
            assert!(lines.is_empty(), "snap {snap}, by {by:?}: {lines:?}");
        }
        // 3 px beside the layer's top.
        drag(&mut document(snap), [13, LAYER[1] - START[1] + 3]);
    }
}

#[test]
fn a_board_near_its_start_stays_where_it_is_dropped() {
    let lines = drag(&mut document(true), [4, 53]);
    assert!(lines.iter().all(|l| l.along != Axis::Y), "no line beside the start: {lines:?}");
}

/// Another zoom, a mask and several boards were not measured, so they draw no line to the start.
#[test]
fn another_zoom_a_mask_or_a_second_board_draws_none() {
    for snap in [true, false] {
        let mut zoomed = document(snap);
        zoomed.ui.views[0].zoom = 0.5;
        zoomed.ui.views[0].clear_pending();
        let mut masked = document(snap);
        masked.run("layer.layerMask.revealAll", json!({})).unwrap();
        let mut two = document(snap);
        let first = two.session.active().unwrap().active_layer.unwrap();
        // Together the boards stay clear of the canvas centre, which would pull them.
        two.run("layer.new.artboard", json!({"rect": [620, 430, 170, 230]})).unwrap();
        two.run("layer.select", json!({"layer": first.0, "mode": "add"})).unwrap();
        assert_eq!(two.session.active().unwrap().selected_layers().len(), 2, "both boards are selected");
        for (case, mut app) in [("zoom", zoomed), ("mask", masked), ("two boards", two)] {
            let lines = drag_only(&mut app, [0, 37]);
            let moved = app.session.active().unwrap().doc.artboards().iter().any(|(_, _, b)| [b.rect.x0, b.rect.y0] == [START[0], START[1] + 37]);
            assert!(moved, "{case}, snap {snap}: the board moves");
            for x in [START[0], (START[0] + START[2]) / 2, START[2]] {
                assert_eq!(span(&lines, Axis::Y, x), None, "{case}, snap {snap}: {lines:?}");
            }
        }
    }
}
