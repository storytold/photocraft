//! #19609: View › Snap To › Slices makes a Move drag snap to the edges of the user slices while View ›
//! Show › Slices is visible, and to the canvas edge once a user slice exists. Every expected edge is
//! read from the rectangles set up here: the slice's edges, the canvas edge, or the raw drag offset.

use super::*;
use crate::canvas::{ToolEvent, tool_event};
use crate::menus::view_cmds::SnapTo;
use serde_json::json;

/// The moving layer's box at the press.
const B: [f64; 4] = [600.0, 400.0, 750.0, 520.0];
/// The user slice.
const SLICE: [f64; 4] = [230.0, 330.0, 370.0, 470.0];
const WIDTH: f64 = 1000.0;
/// Within the snap distance at 100 % (7 screen px pulls, #16858), short of an exact landing.
const NEAR: f64 = 4.0;

/// A 1000 x 800 document at 100 % with layer "b" over `B`, the Move tool on, View › Snap on with only
/// Snap To › Slices checked, and View › Show › Slices on.
fn app_with_b() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": WIDTH as i64, "height": 800})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [500.0, 400.0];
    app.ui.views[0].clear_pending();
    app.run("layer.new.layer", json!({"name": "b"})).unwrap();
    app.run("select.rect", json!({"x": B[0] as i64, "y": B[1] as i64, "width": (B[2] - B[0]) as i64, "height": (B[3] - B[1]) as i64})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.view.snap_to = SnapTo { guides: false, grid: false, layers: false, slices: true, document_bounds: false };
    app.ui.view.extras = true;
    app.ui.view.show.slices = true;
    app
}

fn add_user_slice(app: &mut PhotocraftApp) {
    let [x0, y0, x1, y1] = SLICE;
    app.run("slice.new", json!({"rect": [x0 as i64, y0 as i64, (x1 - x0) as i64, (y1 - y0) as i64]})).unwrap();
}

/// Drag layer "b" by `(dx, dy)` with the Move tool, release and undo; its bounds after the release. The press is
/// the point of B nearest the view's centre, so the pointer stays well inside the canvas window.
fn drag_b(app: &mut PhotocraftApp, dx: f64, dy: f64) -> photocraft_geom::Rect {
    let m = egui::Modifiers::NONE;
    let at = [500.0_f64.clamp(B[0] + 1.0, B[2] - 1.0), 400.0_f64.clamp(B[1] + 1.0, B[3] - 1.0)];
    let to = [at[0] + dx, at[1] + dy];
    tool_event(app, ToolEvent::Down { x: at[0], y: at[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
    let st = app.session.active().unwrap();
    let bounds = st.doc.walk().into_iter().find(|(_, _, l)| l.name == "b").unwrap().2.surface().unwrap().content_bounds();
    app.run("edit.undo", json!({})).unwrap();
    bounds
}

/// The drag that leaves B's left edge `NEAR` px right of the slice's right edge.
fn left_edge_near_slice() -> f64 {
    SLICE[2] + NEAR - B[0]
}

#[test]
fn a_move_drag_snaps_to_a_user_slices_edges_and_the_canvas_edge_while_slices_show() {
    let mut app = app_with_b();
    let to_canvas_edge = WIDTH - NEAR - B[2];
    let b = drag_b(&mut app, to_canvas_edge, 0.0);
    assert_eq!(b.x1 as f64, WIDTH - NEAR, "the automatic whole-image slice alone does not pull");
    add_user_slice(&mut app);
    let b = drag_b(&mut app, to_canvas_edge, 0.0);
    assert_eq!(b.x1 as f64, WIDTH, "B's right edge lands on the canvas edge once a user slice exists");
    let b = drag_b(&mut app, 0.0, SLICE[1] + NEAR - B[1]);
    assert_eq!(b.y0 as f64, SLICE[1], "B's top lands on the slice's top");
    let dx = left_edge_near_slice();
    let b = drag_b(&mut app, dx, 0.0);
    assert_eq!(b.x0 as f64, SLICE[2], "B's left edge lands on the slice's right edge");
    app.ui.view.show.slices = false;
    let b = drag_b(&mut app, dx, 0.0);
    assert_eq!(b.x0 as f64, B[0] + dx, "slices hidden: the raw offset stands");
    app.ui.view.show.slices = true;
    app.ui.view.snap_to.slices = false;
    let b = drag_b(&mut app, dx, 0.0);
    assert_eq!(b.x0 as f64, B[0] + dx, "Snap To › Slices off: the raw offset stands");
    app.ui.view.snap_to.slices = true;
    app.ui.tool = Tool::Triangle;
    let found = targets(&app, 0, &[]).nearest(Axis::Y, SLICE[2] + NEAR, 7.0);
    assert!(found.is_none(), "an unmeasured tool keeps today's behaviour: {found:?}");
}
