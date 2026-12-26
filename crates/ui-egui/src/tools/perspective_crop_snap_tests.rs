//! #11803: with View › Snap and Snap To › Document Bounds on, a Perspective Crop box dragged from
//! the pasteboard beyond a canvas corner starts at that corner, and one started within the snap
//! distance of an edge starts on it, already while it is dragged. Snap off and Document Bounds off are
//! as before. The rule lives in the framework's tool, with its tests; this one drives it through the
//! app's canvas, which hands it View › Snap To.

use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::testing::{ToolEvent, tool_event};

fn press_and_move(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, Modifiers::NONE);
    let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    tool_event(app, ToolEvent::Move { x: mid[0], y: mid[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, Modifiers::NONE);
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    press_and_move(app, from, to);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::NONE);
}

/// Whether the quad's corners are `want` (the drag maps through the view, a fraction of a pixel off).
fn quad_is(app: &PhotocraftApp, want: [[f64; 2]; 4]) -> bool {
    quad(app).is_some_and(|q| q.iter().flatten().zip(want.iter().flatten()).all(|(got, want)| (got - want).abs() < 1e-2))
}

#[test]
fn a_drag_from_beyond_a_corner_starts_at_it_only_with_snap_and_document_bounds_on() {
    // A small document, so the canvas shows it at 100 % with pasteboard all round.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::PerspectiveCrop;
    app.ui.extras.snap = true;
    app.ui.view.snap_to.document_bounds = true;
    let snapped = [[0.0, 0.0], [150.0, 0.0], [150.0, 100.0], [0.0, 100.0]];
    press_and_move(&mut app, [-30.0, -40.0], [150.0, 100.0]);
    assert!(quad_is(&app, snapped), "while dragging: {:?}", quad(&app));
    tool_event(&mut app, ToolEvent::Up { x: 150.0, y: 100.0 }, Modifiers::NONE);
    assert!(quad_is(&app, snapped), "{:?}", quad(&app));
    for (snap, bounds) in [(false, true), (true, false)] {
        cancel(&mut app);
        app.ui.extras.snap = snap;
        app.ui.view.snap_to.document_bounds = bounds;
        drag(&mut app, [-30.0, -40.0], [150.0, 100.0]);
        assert!(quad_is(&app, [[-30.0, -40.0], [150.0, -40.0], [150.0, 100.0], [-30.0, 100.0]]), "snap {snap}, bounds {bounds}: {:?}", quad(&app));
    }
}
