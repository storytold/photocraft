//! #18081: with View › Snap and Snap To › Document Bounds on, a Perspective Crop corner released within 8 screen
//! points of a canvas edge lands on it, at 10 or more it stays where it was released, and the release end of a new
//! box snaps the same way as its press point (#11803). An edge midpoint handle (#11801) snaps its edge the same way. Snap off or Document Bounds off snaps nothing. The rule lives
//! in the framework's quad and tool; these tests drive it through the app's canvas, which hands it View › Snap To.

use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::testing::{ToolEvent, tool_event};

/// A 400 x 300 document at 100 %, so a document pixel is a screen point; the Perspective Crop tool with Snap and
/// Document Bounds as given, and Smart Guides off.
fn app(snap: bool, document_bounds: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].clear_pending();
    app.ui.tool = Tool::PerspectiveCrop;
    app.ui.panels.context_task_bar = false;
    app.ui.view.show.smart_guides = false;
    app.ui.extras.snap = snap;
    app.ui.view.snap_to.document_bounds = document_bounds;
    app
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, Modifiers::NONE);
    let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    tool_event(app, ToolEvent::Move { x: mid[0], y: mid[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::NONE);
}

/// Whether the quad's corners are `want` (the drag maps through the view, a fraction of a pixel off).
fn quad_is(app: &PhotocraftApp, want: [[f64; 2]; 4]) -> bool {
    quad(app).is_some_and(|q| q.iter().flatten().zip(want.iter().flatten()).all(|(got, want)| (got - want).abs() < 1e-2))
}

/// The upright quad of the trials, drawn as a box well inside the canvas.
const BOX: [[f64; 2]; 4] = [[40.0, 40.0], [300.0, 40.0], [300.0, 220.0], [40.0, 220.0]];

/// `app` with [`BOX`] drawn, then its top left corner dragged to `to`; the quad it gives.
fn corner_dragged_to(snap: bool, document_bounds: bool, to: [f64; 2]) -> Box<PhotocraftApp> {
    let mut app = app(snap, document_bounds);
    drag(&mut app, BOX[0], BOX[2]);
    assert!(quad_is(&app, BOX), "the box to start from: {:?}", quad(&app));
    drag(&mut app, BOX[0], to);
    app
}

#[test]
fn a_corner_released_within_eight_points_of_the_canvas_corner_lands_on_it() {
    for to in [[7.0, 7.0], [8.0, 8.0]] {
        let app = corner_dragged_to(true, true, to);
        assert!(quad_is(&app, [[0.0, 0.0], BOX[1], BOX[2], BOX[3]]), "released at {to:?}: {:?}", quad(&app));
    }
}

#[test]
fn a_corner_released_ten_points_or_more_from_the_edges_stays_where_it_was_released() {
    for to in [[10.0, 10.0], [12.0, 12.0], [16.0, 16.0]] {
        let app = corner_dragged_to(true, true, to);
        assert!(quad_is(&app, [to, BOX[1], BOX[2], BOX[3]]), "released at {to:?}: {:?}", quad(&app));
    }
}

#[test]
fn a_corner_near_one_edge_snaps_on_that_axis_only() {
    // The bottom right corner dropped 7 points left of the right edge, far from the bottom one.
    let mut app = app(true, true);
    drag(&mut app, BOX[0], BOX[2]);
    drag(&mut app, BOX[2], [393.0, 250.0]);
    assert!(quad_is(&app, [BOX[0], BOX[1], [400.0, 250.0], BOX[3]]), "{:?}", quad(&app));
}

#[test]
fn the_release_end_of_a_new_box_snaps_like_its_press_point() {
    let mut app = app(true, true);
    drag(&mut app, [7.0, 7.0], [393.0, 250.0]);
    assert!(quad_is(&app, [[0.0, 0.0], [400.0, 0.0], [400.0, 250.0], [0.0, 250.0]]), "{:?}", quad(&app));
}

#[test]
fn with_snap_or_document_bounds_off_nothing_snaps() {
    for (snap, bounds) in [(false, true), (true, false)] {
        let app = corner_dragged_to(snap, bounds, [7.0, 7.0]);
        assert!(quad_is(&app, [[7.0, 7.0], BOX[1], BOX[2], BOX[3]]), "corner, snap {snap}, bounds {bounds}: {:?}", quad(&app));
        let mut app = self::app(snap, bounds);
        drag(&mut app, [60.0, 50.0], [393.0, 296.0]);
        assert!(quad_is(&app, [[60.0, 50.0], [393.0, 50.0], [393.0, 296.0], [60.0, 296.0]]), "box, snap {snap}, bounds {bounds}: {:?}", quad(&app));
    }
}

#[test]
fn an_edge_midpoint_released_within_eight_points_of_the_canvas_edge_moves_its_edge_onto_it() {
    // The right edge's midpoint (300, 130) dropped 7 points from the right edge, then 10 points from it.
    for (to, lands) in [(393.0, 400.0), (390.0, 390.0)] {
        let mut app = app(true, true);
        drag(&mut app, BOX[0], BOX[2]);
        drag(&mut app, [300.0, 130.0], [to, 130.0]);
        assert!(quad_is(&app, [BOX[0], [lands, 40.0], [lands, 220.0], BOX[3]]), "released at x {to}: {:?}", quad(&app));
    }
    for (snap, bounds) in [(false, true), (true, false)] {
        let mut app = app(snap, bounds);
        drag(&mut app, BOX[0], BOX[2]);
        drag(&mut app, [300.0, 130.0], [393.0, 130.0]);
        assert!(quad_is(&app, [BOX[0], [393.0, 40.0], [393.0, 220.0], BOX[3]]), "snap {snap}, bounds {bounds}: {:?}", quad(&app));
    }
}
