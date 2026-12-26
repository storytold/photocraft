//! #18082: during a Perspective Crop handle drag, ⌘ (Ctrl off the Mac) held at the press or pressed in the middle of
//! the drag inverts View › Snap for it: Snap on with it held does not snap to the canvas edges, Snap off with it held
//! does. The rule lives in the framework's quad, with its tests; this one drives the app's canvas, so the press passes the tool host and its
//! ⌘ stand-in (the temporary Move tool only takes ⌘ while nothing is pending, #18083).

use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::testing::{ToolEvent, frame, tool_event};

/// The upright quad of the trials, well inside the canvas.
const BOX: [[f64; 2]; 4] = [[40.0, 40.0], [300.0, 40.0], [300.0, 220.0], [40.0, 220.0]];

/// A drag whose press and first move hold `first`, and whose last move and release hold `last`.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], first: Modifiers, last: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, first);
    let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    tool_event(app, ToolEvent::Move { x: mid[0], y: mid[1], pressure: 1.0 }, first);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, last);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, last);
}

/// Whether the quad's corners are `want` (the drag maps through the view, a fraction of a pixel off).
fn quad_is(app: &PhotocraftApp, want: [[f64; 2]; 4]) -> bool {
    quad(app).is_some_and(|q| q.iter().flatten().zip(want.iter().flatten()).all(|(got, want)| (got - want).abs() < 1e-2))
}

/// [`BOX`] with its top left corner at `corner`.
fn with_corner(corner: [f64; 2]) -> [[f64; 2]; 4] {
    [corner, BOX[1], BOX[2], BOX[3]]
}

#[test]
fn the_command_key_held_or_pressed_mid_drag_inverts_view_snap() {
    // At 100 %, so a document pixel is a screen point.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].clear_pending();
    app.ui.tool = Tool::PerspectiveCrop;
    app.ui.panels.context_task_bar = false;
    app.ui.view.show.smart_guides = false;
    app.ui.view.snap_to.document_bounds = true;
    for (snap, first, corner) in [(true, Modifiers::COMMAND, [7.0, 7.0]), (false, Modifiers::NONE, [0.0, 0.0])] {
        app.ui.extras.snap = snap;
        app.canvas_tools.perspective.tool.set(Some(BOX.map(|[x, y]| craft::behavior::kurbo::Point::new(x, y))));
        frame(&mut app);
        drag(&mut app, BOX[0], [7.0, 7.0], first, Modifiers::COMMAND);
        assert!(quad_is(&app, with_corner(corner)), "Snap {snap}, the key from {first:?}: {:?}", quad(&app));
    }
}
