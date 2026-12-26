//! #18081: with View › Snap and Snap To › Document Bounds on, a Perspective Crop corner released near a canvas edge
//! lands on it, and so do the release end of a new box (#11803) and an edge midpoint handle (#11801). Snap off or
//! Document Bounds off snaps nothing. The rule and its distances live in the framework's quad and tool, with their
//! tests; this one drives it through the app's canvas, which hands it View › Snap To.

use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::testing::{ToolEvent, frame, tool_event};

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

#[test]
fn corners_box_ends_and_midpoints_snap_only_with_snap_and_document_bounds_on() {
    // At 100 %, so a document pixel is a screen point.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].clear_pending();
    app.ui.tool = Tool::PerspectiveCrop;
    app.ui.panels.context_task_bar = false;
    app.ui.view.show.smart_guides = false;
    app.ui.extras.snap = true;
    app.ui.view.snap_to.document_bounds = true;

    // A new box, released near the right edge; then its corner near the edges; then, on a fresh box, its right edge's
    // midpoint.
    drag(&mut app, [60.0, 50.0], [393.0, 250.0]);
    assert!(quad_is(&app, [[60.0, 50.0], [400.0, 50.0], [400.0, 250.0], [60.0, 250.0]]), "{:?}", quad(&app));
    drag(&mut app, [60.0, 50.0], [7.0, 7.0]);
    assert!(quad_is(&app, [[0.0, 0.0], [400.0, 50.0], [400.0, 250.0], [60.0, 250.0]]), "{:?}", quad(&app));
    app.canvas_tools.perspective.tool.set(Some(BOX.map(|[x, y]| craft::behavior::kurbo::Point::new(x, y))));
    frame(&mut app);
    drag(&mut app, [300.0, 130.0], [393.0, 130.0]);
    assert!(quad_is(&app, [BOX[0], [400.0, 40.0], [400.0, 220.0], BOX[3]]), "{:?}", quad(&app));

    for (snap, bounds) in [(false, true), (true, false)] {
        app.ui.extras.snap = snap;
        app.ui.view.snap_to.document_bounds = bounds;
        app.canvas_tools.perspective.tool.set(Some(BOX.map(|[x, y]| craft::behavior::kurbo::Point::new(x, y))));
        frame(&mut app);
        drag(&mut app, BOX[0], [7.0, 7.0]);
        assert!(quad_is(&app, [[7.0, 7.0], BOX[1], BOX[2], BOX[3]]), "snap {snap}, bounds {bounds}: {:?}", quad(&app));
        // A new box released within reach of the right and bottom edges stays where it was released.
        cancel(&mut app);
        drag(&mut app, [60.0, 50.0], [393.0, 296.0]);
        assert!(quad_is(&app, [[60.0, 50.0], [393.0, 50.0], [393.0, 296.0], [60.0, 296.0]]), "box, snap {snap}, bounds {bounds}: {:?}", quad(&app));
    }
}
