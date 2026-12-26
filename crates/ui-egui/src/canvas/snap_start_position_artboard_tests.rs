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

/// A 1000 x 800 document at 100 % with the selected board at `start` holding a layer at [`LAYER`], the Move tool
/// without Auto-Select, Snap and Smart Guides on.
fn document(start: [i32; 4]) -> Box<PhotocraftApp> {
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
    app.ui.extras.snap = true;
    app.ui.view.show.smart_guides = true;
    app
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

/// [`drag_from`] of the board at [`START`], which must end exactly `by` from there; the drag is taken back.
fn drag(app: &mut PhotocraftApp, by: [i32; 2]) -> Vec<SnapLine> {
    let lines = drag_from(app, START, by);
    let st = app.session.active().unwrap();
    let r = st.doc.layer(st.active_layer.unwrap()).unwrap().artboard().unwrap().rect;
    assert_eq!([r.x0, r.y0, r.x1, r.y1], [START[0] + by[0], START[1] + by[1], START[2] + by[0], START[3] + by[1]], "nothing pulls");
    app.run("edit.undo", json!({})).unwrap();
    lines
}

/// The span of the line along `along` at `at`.
fn span(lines: &[SnapLine], along: Axis, at: i32) -> Option<(f64, f64)> {
    lines.iter().find(|l| l.along == along && (l.position - f64::from(at)).abs() < 1e-6).and_then(|l| l.span)
}

#[test]
fn a_board_lines_up_with_its_start_and_not_with_its_layers_start() {
    let mut app = document(START);
    // The board and its start overlap, so the centre line shows that it runs between the two centres.
    let lines = drag(&mut app, [43, 0]);
    assert_eq!(span(&lines, Axis::X, 260), Some((350.0, 393.0)), "{lines:?}");
    let lines = drag(&mut app, [4, 53]);
    assert!(lines.iter().all(|l| l.along != Axis::Y), "no line beside the start: {lines:?}");
    // 3 px beside the top its layer had: no pull.
    drag(&mut app, [13, LAYER[1] - START[1] + 3]);
    for snap in [true, false] {
        app.ui.extras.snap = snap;
        let lines = drag(&mut app, [0, 37]);
        assert_eq!(span(&lines, Axis::Y, 150), Some((100.0, 457.0)), "snap {snap}: {lines:?}");
        assert_eq!(span(&lines, Axis::Y, 550), Some((100.0, 457.0)), "snap {snap}: {lines:?}");
        assert_eq!(span(&lines, Axis::Y, 350), Some((260.0, 297.0)), "snap {snap}: {lines:?}");
        // The board's top on the top its layer had.
        let lines = drag(&mut app, [13, LAYER[1] - START[1]]);
        assert!(lines.is_empty(), "snap {snap}: {lines:?}");
    }
    // Another zoom was not measured, so it draws no line to the start.
    app.ui.extras.snap = true;
    app.ui.views[0].zoom = 0.5;
    app.ui.views[0].clear_pending();
    let lines = drag(&mut app, [0, 37]);
    assert_eq!(span(&lines, Axis::Y, START[0]), None, "zoom: {lines:?}");
}

/// With Snap on the canvas edge is a target at the board's left too, but its line is not painted: the start's must be there.
#[test]
fn a_board_on_the_canvas_edge_draws_both_edges() {
    let start = [0, 0, 400, 400];
    let lines = drag_from(&mut document(start), start, [0, 37]);
    for x in [0.0, 400.0] {
        let painted = lines.iter().any(|l| l.kind.is_smart() && l.along == Axis::Y && (l.position - x).abs() < 1e-6);
        assert!(painted, "x {x}: {lines:?}");
    }
}
