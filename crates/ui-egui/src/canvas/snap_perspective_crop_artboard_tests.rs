//! #18087: with View › Snap on, a Perspective Crop box drag that starts within the snap distance of an artboard edge
//! starts on that edge, as the reference application's does. Snap off, a press far from any edge and a document
//! without artboards (even with a plain layer's edge beside the press) start where the press was. Every expected point
//! is read from the rectangles set up here: the board's right edge or the raw press.

use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::{ToolEvent, tool_event};
use crate::menus::view_cmds::SnapTo;

/// The artboard's board, and the plain layer's box in the document without artboards.
const BOARD: [i32; 4] = [100, 300, 500, 600];
/// Within the snap distance at 100 % (7 screen px pulls, #16858), short of an exact landing.
const NEAR: f64 = 6.0;
/// Where every drag ends, well away from any edge.
const END: [f64; 2] = [700.0, 550.0];

/// A 1000 x 800 document at 100 % around its centre, View › Snap on with Snap To › Layers and Document Bounds, and the
/// Perspective Crop tool.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [500.0, 400.0];
    app.ui.views[0].clear_pending();
    app.ui.panels.context_task_bar = false;
    app.ui.tool = Tool::PerspectiveCrop;
    app.ui.extras.snap = true;
    app.ui.view.snap_to = SnapTo { guides: false, grid: false, layers: true, slices: false, document_bounds: true };
    app
}

/// [`app`] with an empty artboard over `BOARD`.
fn app_with_board() -> Box<PhotocraftApp> {
    let mut app = app();
    app.session
        .edit("artboard", |doc, _| {
            let mut board = photocraft_doc::Layer::group("Artboard 1", vec![]);
            if let photocraft_doc::LayerContent::Group(g) = &mut board.content {
                g.artboard = Some(photocraft_doc::Artboard {
                    rect: photocraft_geom::Rect::new(BOARD[0], BOARD[1], BOARD[2], BOARD[3]),
                    background: Default::default(),
                    preset: String::new(),
                });
            }
            doc.insert_above(None, board);
            Ok(())
        })
        .unwrap();
    app
}

/// [`app`] without artboards, with a pixel layer filled over `BOARD`: its edges are where the board's would be.
fn app_with_plain_layer() -> Box<PhotocraftApp> {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "plain"})).unwrap();
    let [x0, y0, x1, y1] = BOARD;
    app.run("select.rect", json!({"x": x0, "y": y0, "width": x1 - x0, "height": y1 - y0})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::PerspectiveCrop;
    app
}

/// Drags a box from `from` to [`END`] and gives the quad's top-left corner.
fn drag_start(app: &mut PhotocraftApp, from: [f64; 2]) -> [f64; 2] {
    let m = Modifiers::NONE;
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: (from[0] + END[0]) / 2.0, y: (from[1] + END[1]) / 2.0, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: END[0], y: END[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: END[0], y: END[1] }, m);
    let quad = crate::perspective_crop_ui::quad(app).expect("the drag draws a quad");
    assert!((quad[2][0] - END[0]).abs() < 1e-2 && (quad[2][1] - END[1]).abs() < 1e-2, "the drag ends where released: {quad:?}");
    quad[0]
}

fn close(got: [f64; 2], want: [f64; 2]) -> bool {
    (got[0] - want[0]).abs() < 1e-2 && (got[1] - want[1]).abs() < 1e-2
}

/// The board's right edge, and a press `NEAR` px right of it at the height of the view's centre.
fn edge_and_press() -> (f64, [f64; 2]) {
    let edge = f64::from(BOARD[2]);
    (edge, [edge + NEAR, 400.0])
}

#[test]
fn a_drag_started_near_an_artboard_edge_starts_on_it() {
    let (edge, press) = edge_and_press();
    let mut app = app_with_board();
    let start = drag_start(&mut app, press);
    assert!(close(start, [edge, press[1]]), "the start lands on the board's right edge, its height kept: {start:?}");
    // From the other side, inside the board, too.
    let mut app = app_with_board();
    let start = drag_start(&mut app, [edge - NEAR, press[1]]);
    assert!(close(start, [edge, press[1]]), "from inside the board: {start:?}");
}

#[test]
fn snap_off_or_a_press_far_from_the_edge_starts_where_it_was() {
    let (edge, press) = edge_and_press();
    let mut app = app_with_board();
    app.ui.extras.snap = false;
    assert!(close(drag_start(&mut app, press), press), "View › Snap off");
    let far = [edge + 30.0, press[1]];
    let mut app = app_with_board();
    assert!(close(drag_start(&mut app, far), far), "beyond the snap distance");
}

#[test]
fn without_artboards_a_layer_edge_beside_the_press_does_not_pull() {
    let (_, press) = edge_and_press();
    let mut app = app_with_plain_layer();
    assert!(close(drag_start(&mut app, press), press), "a plain layer's edge is no start target, as before");
}
