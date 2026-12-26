//! #27922: the Background layer is no Snap To > Layers target, so its edges, which are the canvas edges, pull only
//! with Snap To > Document Bounds. The same goes for another layer that fills the canvas (#32908).

use craft::behavior::Axis;
use craft::behavior::geometry::SnapLine;
use serde_json::json;

use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// The issue's document: 1000 x 800, white Background, A (100,100)-(300,260), C (400,100)-(500,200) and B
/// (600,400)-(750,520) on top and active; the Move tool without Auto-Select and Snap on, with only the given Snap To
/// targets. The view stays fitted: the 4 px offsets below are within the snap distance at any zoom that fits.
fn test_document(layers: bool, document_bounds: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    for (name, rect) in [("A", [100, 100, 200, 160]), ("C", [400, 100, 100, 100]), ("B", [600, 400, 150, 120])] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        app.run("select.rect", json!({"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]})).unwrap();
        app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    let doc = &app.session.active().unwrap().doc;
    assert!(doc.background().is_some(), "the document has a Background");
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = true;
    app.ui.view.show.smart_guides = true;
    let to = &mut app.ui.view.snap_to;
    (to.guides, to.grid, to.slices) = (false, false, false);
    (to.layers, to.document_bounds) = (layers, document_bounds);
    app
}

/// Drags B from its centre by `by`: the lines of the last move, and B's left and top edge after the release.
fn drag_b(app: &mut PhotocraftApp, by: [f64; 2]) -> (Vec<SnapLine>, [i32; 2]) {
    let m = egui::Modifiers::NONE;
    let (x, y) = (675.0 + by[0], 460.0 + by[1]);
    tool_event(app, ToolEvent::Down { x: 675.0, y: 460.0, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: 675.0 + by[0] / 2.0, y: 460.0 + by[1] / 2.0, pressure: 1.0 }, m);
    let lines = tool_event_response(app, ToolEvent::Move { x, y, pressure: 1.0 }, m).snapped;
    tool_event(app, ToolEvent::Up { x, y }, m);
    let st = app.session.active().unwrap();
    let b = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
    (lines, [b.x0, b.y0])
}

#[test]
fn layers_only_does_not_pull_to_the_canvas_edges() {
    // B's right edge to 996, its bottom edge to 796 and its left edge to -4.
    for (by, ends) in [([246.0, 0.0], [846, 400]), ([0.0, 276.0], [600, 676]), ([-604.0, 0.0], [-4, 400])] {
        assert_eq!(drag_b(&mut test_document(true, false), by).1, ends, "dragged by {by:?}");
    }
}

/// #32908: a layer that fills the canvas does not pull to the canvas edges either; one that only touches them does.
#[test]
fn a_layer_pulls_to_the_canvas_edges_only_when_it_does_not_fill_the_canvas() {
    let (full, partial) = ([0, 0, 1000, 800], [550, 300, 450, 500]);
    // B's right edge to 996, its left edge to -4 and its top edge to -4.
    for (rect, document_bounds, by, ends) in [
        (full, false, [246.0, 0.0], [846, 400]),
        (full, false, [-604.0, 0.0], [-4, 400]),
        (full, false, [0.0, -404.0], [600, -4]),
        (full, true, [246.0, 0.0], [850, 400]),
        (partial, false, [246.0, 0.0], [850, 400]),
    ] {
        let mut app = test_document(true, document_bounds);
        let b = app.session.active().unwrap().active_layer.unwrap();
        let background = app.session.active().unwrap().doc.background().unwrap().id;
        app.run("layer.select", json!({"layer": background.0})).unwrap();
        app.run("layer.new.layer", json!({"name": "F"})).unwrap();
        app.run("select.rect", json!({"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]})).unwrap();
        app.run("edit.fill", json!({"color": "#eeeeee"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.run("layer.select", json!({"layer": b.0})).unwrap();
        assert_eq!(drag_b(&mut app, by).1, ends, "F {rect:?}, document bounds {document_bounds}, dragged by {by:?}");
    }
}

/// A layer that fills the canvas stays a neighbour for equal spacing, though it adds no edge targets: with a layer at
/// (1100,100)-(1200,200), B dragged to x 1306 pulls to 1300, which leaves the 100 px gap between the two.
#[test]
fn a_layer_that_fills_the_canvas_still_spaces_equally() {
    let mut app = test_document(true, false);
    let b = app.session.active().unwrap().active_layer.unwrap();
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    app.run("layer.new.layer", json!({"name": "F"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 1000, "height": 800})).unwrap();
    app.run("edit.fill", json!({"color": "#eeeeee"})).unwrap();
    app.run("layer.new.layer", json!({"name": "D"})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#cc3333"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.translate", json!({"dx": 1000, "dy": 0})).unwrap();
    app.run("layer.select", json!({"layer": b.0})).unwrap();
    assert_eq!(drag_b(&mut app, [706.0, -280.0]).1, [1300, 120]);
}

#[test]
fn layers_only_still_pulls_to_other_layers() {
    // B's left edge to 104, 4 px off A's, and to 404, 4 px off C's.
    for (dx, left) in [(-496.0, 100), (-196.0, 400)] {
        assert_eq!(drag_b(&mut test_document(true, false), [dx, 0.0]).1, [left, 400], "dragged by {dx}");
    }
}

#[test]
fn document_bounds_only_still_pulls_to_the_canvas_edges() {
    for (by, ends) in [([246.0, 0.0], [850, 400]), ([0.0, 276.0], [600, 680])] {
        assert_eq!(drag_b(&mut test_document(false, true), by).1, ends, "dragged by {by:?}");
    }
}

/// The canvas centre goes with Document Bounds too, as measured: Layers alone neither pulls to it nor draws its line.
#[test]
fn the_canvas_centre_pulls_only_with_document_bounds() {
    for (layers, document_bounds, top) in [(true, false, 344), (false, true, 340)] {
        let mut app = test_document(layers, document_bounds);
        // Away from y=400 first, or the top of B's own start position would be a target there.
        assert_eq!(drag_b(&mut app, [0.0, 37.0]).1, [600, 437]);
        // B's centre from y=497 to 404, 4 px off the canvas centre.
        let (lines, at) = drag_b(&mut app, [0.0, -93.0]);
        assert_eq!(at, [600, top], "layers {layers}, document bounds {document_bounds}");
        let drawn = lines.iter().any(|l| l.along == Axis::X && l.position == 400.0);
        assert_eq!(drawn, document_bounds, "the line at y=400: {lines:?}");
    }
}

/// With Snap off nothing pulls and a line only marks an exact coincidence; the canvas centre keeps its line.
#[test]
fn snap_off_still_marks_the_canvas_centre() {
    let mut app = test_document(true, true);
    app.ui.extras.snap = false;
    let (lines, at) = drag_b(&mut app, [0.0, -60.0]);
    assert_eq!(at, [600, 340]);
    assert!(lines.iter().any(|l| l.along == Axis::X && l.position == 400.0 && l.kind.is_smart()), "B's centre on y=400: {lines:?}");
}
