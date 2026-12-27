//! #18082: during a Perspective Crop handle drag, ⌘ (Ctrl off the Mac) held at the press or pressed in the middle of
//! the drag inverts View › Snap for it: Snap on with it held does not snap to the canvas edges, Snap off with it held
//! does. Without it the drag follows View › Snap (#18081). The key changes nothing else: the same quad as a plain drag
//! away from the edges, and the same cursor. These drive the app's canvas, so the press passes the tool host and its
//! ⌘ stand-in (the temporary Move tool only takes ⌘ while nothing is pending, #18083).

use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::testing::{ToolEvent, tool_event, tool_event_response};

/// A 400 x 300 document at 100 %, so a document pixel is a screen point; the Perspective Crop tool with Snap as given,
/// Snap To › Document Bounds on and Smart Guides off, and an upright quad [`BOX`] drawn.
fn app(snap: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].clear_pending();
    app.ui.tool = Tool::PerspectiveCrop;
    app.ui.panels.context_task_bar = false;
    app.ui.view.show.smart_guides = false;
    app.ui.view.snap_to.document_bounds = true;
    // The box is drawn with Snap off, so it lies exactly where it was dragged.
    app.ui.extras.snap = false;
    drag(&mut app, BOX[0], BOX[2], Modifiers::NONE, Modifiers::NONE);
    assert!(quad_is(&app, BOX), "the box to start from: {:?}", quad(&app));
    app.ui.extras.snap = snap;
    app
}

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

const CMD: Modifiers = Modifiers::COMMAND;
const NONE: Modifiers = Modifiers::NONE;

#[test]
fn the_command_key_held_from_the_press_inverts_view_snap() {
    let mut app = app(true);
    drag(&mut app, BOX[0], [7.0, 7.0], CMD, CMD);
    assert!(quad_is(&app, with_corner([7.0, 7.0])), "Snap on with the key: no snap, {:?}", quad(&app));
    let mut app = self::app(false);
    drag(&mut app, BOX[0], [7.0, 7.0], CMD, CMD);
    assert!(quad_is(&app, with_corner([0.0, 0.0])), "Snap off with the key: snaps, {:?}", quad(&app));
}

#[test]
fn the_command_key_pressed_mid_drag_inverts_view_snap() {
    let mut app = app(true);
    drag(&mut app, BOX[0], [7.0, 7.0], NONE, CMD);
    assert!(quad_is(&app, with_corner([7.0, 7.0])), "Snap on: {:?}", quad(&app));
    let mut app = self::app(false);
    drag(&mut app, BOX[0], [7.0, 7.0], NONE, CMD);
    assert!(quad_is(&app, with_corner([0.0, 0.0])), "Snap off: {:?}", quad(&app));
}

#[test]
fn without_the_key_a_handle_drag_follows_view_snap() {
    let mut app = app(true);
    drag(&mut app, BOX[0], [7.0, 7.0], NONE, NONE);
    assert!(quad_is(&app, with_corner([0.0, 0.0])), "Snap on: {:?}", quad(&app));
    let mut app = self::app(false);
    drag(&mut app, BOX[0], [7.0, 7.0], NONE, NONE);
    assert!(quad_is(&app, with_corner([7.0, 7.0])), "Snap off: {:?}", quad(&app));
}

#[test]
fn the_command_key_changes_neither_the_drags_shape_nor_the_cursor() {
    for snap in [true, false] {
        // A corner drag and a whole-quad drag away from the edges give the same quad with and without the key.
        for (from, to) in [(BOX[0], [120.0, 90.0]), ([150.0, 120.0], [180.0, 150.0])] {
            let mut plain = app(snap);
            drag(&mut plain, from, to, NONE, NONE);
            let mut held = app(snap);
            drag(&mut held, from, to, CMD, CMD);
            assert!(quad(&plain).is_some() && quad(&plain) != Some(BOX), "the plain drag moved the quad: {:?}", quad(&plain));
            assert_eq!(quad(&held), quad(&plain), "snap {snap}, {from:?} to {to:?}");
        }
        // Over a corner, the key leaves the cursor as it is.
        let mut app = app(snap);
        let plain = tool_event_response(&mut app, ToolEvent::Move { x: BOX[0][0], y: BOX[0][1], pressure: 1.0 }, NONE).cursor;
        let held = tool_event_response(&mut app, ToolEvent::Move { x: BOX[0][0], y: BOX[0][1], pressure: 1.0 }, CMD).cursor;
        assert_eq!(held, plain, "snap {snap}");
    }
}
