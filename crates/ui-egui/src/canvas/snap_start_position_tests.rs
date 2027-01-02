//! #16855: a Move-tool drag of one layer lines the layer up with its own start position: the rectangle the drag started
//! from draws the lines of any other layer's box (edges and centres), but does not pull (#28344).
//! Every expected value below is derived from the rectangles this file sets up, never a fixed literal:
//! an edge guide runs from the far end of the live box to the far end of the start box.

use super::*;
use crate::canvas::document_display::CanvasHost;
use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use craft::behavior::geometry::SnapLine;
use serde_json::json;

/// The moving layer's box at the press. Its centre is off the document's centre line on both axes.
const M: [f64; 4] = [600.0, 420.0, 750.0, 540.0];
/// A quiet other layer, far from the drag paths used here.
const S: [f64; 4] = [100.0, 100.0, 300.0, 260.0];

fn app_with_mover() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    // The 1000 x 800 document centred in the frames' window: every document point these tests use
    // lands on the canvas.
    app.ui.views[0].center = [500.0, 400.0];
    app.ui.views[0].clear_pending();
    app.run("layer.new.layer", json!({"name": "still"})).unwrap();
    app.run("select.rect", json!({"x": S[0] as i64, "y": S[1] as i64, "width": (S[2] - S[0]) as i64, "height": (S[3] - S[1]) as i64})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("layer.new.layer", json!({"name": "mover"})).unwrap();
    app.run("select.rect", json!({"x": M[0] as i64, "y": M[1] as i64, "width": (M[2] - M[0]) as i64, "height": (M[3] - M[1]) as i64})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.select", json!({"name": "mover"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.view.show.smart_guides = true;
    app
}

fn bounds_of(app: &PhotocraftApp, name: &str) -> photocraft_geom::Rect {
    let st = app.session.active().unwrap();
    st.doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap().2.surface().unwrap().content_bounds()
}

fn mover_id(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

/// The press at the mover's centre; the Move to `to`, with the drag left live, giving that move's snap lines.
fn drag_move(app: &mut PhotocraftApp, to: [f64; 2]) -> Vec<SnapLine> {
    let m = egui::Modifiers::NONE;
    let at = [(M[0] + M[2]) / 2.0, (M[1] + M[3]) / 2.0];
    tool_event(app, ToolEvent::Down { x: at[0], y: at[1], pressure: 1.0 }, m);
    tool_event_response(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m).snapped
}

fn drag_up(app: &mut PhotocraftApp, to: [f64; 2]) {
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, egui::Modifiers::NONE);
}

/// Another Move sample of a drag that is already down, giving that sample's snap lines.
fn drag_more(app: &mut PhotocraftApp, to: [f64; 2]) -> Vec<SnapLine> {
    tool_event_response(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, egui::Modifiers::NONE).snapped
}

/// The id of the layer named `name`.
fn layer_id(app: &PhotocraftApp, name: &str) -> LayerId {
    let st = app.session.active().unwrap();
    st.doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap().2.id
}

/// The horizontal (across y) line at `at`.
fn h_line(lines: &[SnapLine], at: f64) -> Option<&SnapLine> {
    lines.iter().find(|l| l.along == Axis::X && (l.position - at).abs() < 1e-9)
}

/// The vertical (across x) line at `at`.
fn v_line(lines: &[SnapLine], at: f64) -> Option<&SnapLine> {
    lines.iter().find(|l| l.along == Axis::Y && (l.position - at).abs() < 1e-9)
}

/// A target of kind at `at`, with the mover excluded as during a layers drag.
fn near(app: &PhotocraftApp, exclude: &[LayerId], along: Axis, at: f64) -> Option<(SnapKind, f64)> {
    targets(app, 0, exclude).nearest(along, at + 0.5, 1.0).map(|t| (t.kind, t.position))
}

/// Done when 1: a horizontal drag with y unchanged lines the live box up with its start box - the
/// top, bottom and centre of the start box each draw their line; the edge lines run from the far
/// end of one box to the far end of the other.
/// Red without the start box: on old `upstream/main` `build` adds no rect for the press box, so no
/// line stands at M's top, bottom or centre.
#[test]
fn the_start_position_lines_up_under_a_drag() {
    let mut app = app_with_mover();
    // End the drag where the live box's right edge sits 13 px past the quiet layer's right edge:
    // no x anchor of the live box is within the snap distance of any other target, and y is unchanged.
    let dx = S[2] + 13.0 - M[2];
    let to = [(M[0] + M[2]) / 2.0 + dx, (M[1] + M[3]) / 2.0];
    let lines = drag_move(&mut app, to);
    let (lo, hi) = (M[0] + dx, M[2] + dx); // the live box along x
    let top = h_line(&lines, M[1]).expect("a line at the start box's top edge");
    assert_eq!(top.kind, SnapKind::LayerEdge);
    assert_eq!(top.span, Some((lo.min(M[0]), hi.max(M[2]))), "end of the live box to end of the start box");
    let bottom = h_line(&lines, M[3]).expect("a line at the start box's bottom edge");
    assert_eq!(bottom.kind, SnapKind::LayerEdge);
    assert_eq!(bottom.span, Some((lo.min(M[0]), hi.max(M[2]))));
    let centre = h_line(&lines, (M[1] + M[3]) / 2.0).expect("a line at the start box's centre");
    assert_eq!(centre.kind, SnapKind::LayerCenter);
    let (live_centre, start_centre) = (lo.midpoint(hi), M[0].midpoint(M[2]));
    assert_eq!(centre.span, Some((live_centre, start_centre)), "between the live and start centres only");
    assert!(lines.iter().all(|l| l.along == Axis::X), "the x drag lands past every vertical target: {lines:?}");
    // Two more Move samples, then the pointer back at the press point: the start box stays the box
    // at the press, so the coincident box lines up with its own press edges and the release commits
    // no offset.
    let further = [(M[0] + M[2]) / 2.0 + dx - 200.0, (M[1] + M[3]) / 2.0];
    let _further = drag_more(&mut app, further);
    let _further = drag_more(&mut app, [further[0] - 200.0, further[1]]);
    let at = [(M[0] + M[2]) / 2.0, (M[1] + M[3]) / 2.0];
    let back = drag_more(&mut app, at);
    let top = h_line(&back, M[1]).expect("the press box's top edge still draws after several samples");
    assert_eq!(top.kind, SnapKind::LayerEdge);
    let bottom = h_line(&back, M[3]).expect("the press box's bottom edge still draws after several samples");
    assert_eq!(bottom.kind, SnapKind::LayerEdge);
    drag_up(&mut app, at);
    let b = bounds_of(&app, "mover");
    assert_eq!((b.x0, b.y0, b.x1, b.y1), (M[0] as i32, M[1] as i32, M[2] as i32, M[3] as i32), "a drag back to the press point commits offset 0");
}

/// Two selected layers dragged together draw the lines of where each of them started, but are not pulled there (#28346).
#[test]
fn two_layers_dragged_together_mark_their_start_positions_without_a_pull() {
    let mut app = app_with_mover();
    let (mover, still) = (mover_id(&app), layer_id(&app, "still"));
    app.run("layer.select", json!({"name": "still", "mode": "add"})).unwrap();
    let moving = [mover, still];
    // 100 px right puts the pair's left edge on the centre the quiet layer started with; 300 px down is clear of everything.
    let centre = S[0].midpoint(S[2]);
    assert_eq!(S[0] + 100.0, centre);
    let to = [(M[0] + M[2]) / 2.0 + 100.0, (M[1] + M[3]) / 2.0 + 300.0];
    let lines = drag_move(&mut app, to);
    assert_eq!(v_line(&lines, centre).expect("the quiet layer's start centre is marked").kind, SnapKind::LayerCenter);
    for (along, at) in [(Axis::Y, M[0]), (Axis::Y, M[2]), (Axis::Y, centre), (Axis::X, M[1]), (Axis::X, M[3]), (Axis::X, (M[1] + M[3]) / 2.0)] {
        assert_eq!(near(&app, &moving, along, at), None, "{along:?} {at}: the start boxes of a two-layer drag do not pull");
    }
    drag_up(&mut app, to);
    assert_eq!(["mover", "still"].map(|name| bounds_of(&app, name).x0), [M[0] as i32 + 100, S[0] as i32 + 100], "both moved");
}

/// A tool change cancels a running drag: it moves nothing, nor does the release after it.
#[test]
fn a_cancelled_drag_moves_nothing() {
    let mut app = app_with_mover();
    let to = [M[0] + 175.0, M[1] + 90.0];
    drag_move(&mut app, to);
    assert!(app.canvas_tools.mover.dragging());
    let ctx = app.ctx().clone();
    let host = CanvasHost::primary(&app, 0);
    crate::canvas::tools::tool_changed(&mut app, &ctx, host);
    assert!(!app.canvas_tools.mover.dragging(), "the cancel ended the drag");
    drag_up(&mut app, to);
    let b = bounds_of(&app, "mover");
    assert_eq!([b.x0, b.y0], [M[0] as i32, M[1] as i32]);
}
