//! #28327: where the Free Transform box and the Move tool's transform controls take a press, in screen pixels at 100 %
//! display scale: an edge from 1 to 12 px outside its line, a handle within 11 px, rotation from 13 px.
//! Measured on a 200x150 box.

use craft::behavior::kurbo::{Affine, Point};
use craft::behavior::{CanvasView, Cursor, CursorIcon, PaintedCursor};
use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{session_bands, testing};
use crate::state::Tool;

/// The box of [`app`]: left, top, right, bottom.
const BOX: [f64; 4] = [200.0, 200.0, 400.0, 350.0];

/// A layer of `size` at 200,200 on a white Background at `zoom`, with Free Transform open on it (`session`) or under the
/// Move tool's transform controls.
fn app(session: bool, size: [f64; 2], zoom: f32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    for (command, params) in [
        ("file.new", json!({"width": 600, "height": 550, "background": "white"})),
        ("layer.new.layer", json!({"name": "A"})),
        ("select.rect", json!({"x": 200, "y": 200, "width": size[0], "height": size[1]})),
        ("edit.fill", json!({"contents": "color", "color": "#ff0000"})),
        ("select.deselect", json!({})),
    ] {
        app.run(command, params).unwrap();
    }
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    app.ui.tool_options.move_auto_select = true;
    app.ui.tool_options.move_target = "layer".into();
    app.ui.panels.context_task_bar = false;
    app.ui.extras.snap = false;
    app.sync_views();
    app.ui.views[0].zoom = zoom;
    app.ui.views[0].center = [200.0 + size[0] as f32 / 2.0, 200.0 + size[1] as f32 / 2.0];
    app.ui.views[0].clear_pending();
    testing::shown(&mut app);
    if session {
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
        testing::shown(&mut app);
    }
    app
}

/// What a press does, as the pointer over it promises.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Zone {
    /// An edge's scaling.
    Edge,
    Corner,
    Rotate,
    /// The box or layer moves, or the press is the Move tool's.
    Other,
}

fn zone(app: &mut PhotocraftApp, at: [f64; 2]) -> Zone {
    testing::move_to(app, at, Modifiers::NONE);
    match craft::ui::runtime::cursor::current(app.ctx()).expect("the canvas supplies a pointer") {
        Cursor::System(CursorIcon::ResizeHorizontal | CursorIcon::ResizeVertical) => Zone::Edge,
        Cursor::System(CursorIcon::ResizeNwSe | CursorIcon::ResizeNeSw) => Zone::Corner,
        Cursor::Painted(PaintedCursor::Turn { .. }) => Zone::Rotate,
        _ => Zone::Other,
    }
}

/// `out` screen pixels outside each side of [`BOX`], `along` from the middle of the side.
fn beside(out: f64, along: f64, zoom: f32) -> [[f64; 2]; 4] {
    let (out, along) = (out / f64::from(zoom), along / f64::from(zoom));
    let [left, top, right, bottom] = BOX;
    let (x, y) = ((left + right) / 2.0 + along, (top + bottom) / 2.0 + along);
    [[x, top - out], [right + out, y], [x, bottom + out], [left - out, y]]
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], by: [f64; 2]) {
    let to = [from[0] + by[0], from[1] + by[1]];
    testing::press(app, from, Modifiers::NONE);
    testing::move_to(app, [from[0] + by[0] / 2.0, from[1] + by[1] / 2.0], Modifiers::NONE);
    testing::move_to(app, to, Modifiers::NONE);
    testing::release(app, to, Modifiers::NONE);
}

fn quad(app: &PhotocraftApp) -> [[f64; 2]; 4] {
    app.ui.transform.as_ref().expect("the session is open").quad_array()
}

#[test]
fn the_pointer_shows_the_measured_zones_across_and_along_the_edges() {
    for session in [true, false] {
        for zoom in [1.0, 2.0] {
            let mut app = app(session, [200.0, 150.0], zoom);
            // Past the rotate band the outside is the session's to turn, or the Move tool's.
            let far = if session { Zone::Rotate } else { Zone::Other };
            for (out, along, expected) in [
                // Between the handles.
                (-4.0, 32.0, Zone::Other),
                (0.0, 32.0, Zone::Other),
                (1.0, 32.0, Zone::Edge),
                (12.0, 32.0, Zone::Edge),
                (13.0, 32.0, Zone::Rotate),
                (24.0, 32.0, Zone::Rotate),
                (26.0, 32.0, far),
                // At the middle handle.
                (-10.5, 0.0, Zone::Edge),
                (-13.0, 0.0, Zone::Other),
                (-4.0, 8.0, Zone::Edge),
                (-4.0, -8.0, Zone::Edge),
                (-4.0, 13.0, Zone::Other),
            ] {
                for at in beside(out, along, zoom) {
                    assert_eq!(zone(&mut app, at), expected, "session {session}, zoom {zoom}: {out} outside, {along} along, {at:?}");
                }
            }
            // At the bottom right corner: 8 px before it, inside and outside the right edge, then the edge again.
            let at = |x: f64, y: f64| [BOX[2] + x / f64::from(zoom), BOX[3] + y / f64::from(zoom)];
            for (point, expected) in [(at(-4.0, -8.0), Zone::Corner), (at(4.0, -8.0), Zone::Corner), (at(4.0, 8.0), Zone::Corner), (at(4.0, -13.0), Zone::Edge)]
            {
                assert_eq!(zone(&mut app, point), expected, "session {session}, zoom {zoom}: {point:?}");
            }
        }
    }
}

#[test]
fn a_drag_does_what_its_zone_says() {
    for session in [true, false] {
        for side in 0..4 {
            let mut scaled = app(session, [200.0, 150.0], 1.0);
            drag(&mut scaled, beside(12.0, 32.0, 1.0)[side], [30.0, 30.0]);
            let [a, b, c, _] = quad(&scaled);
            assert!((a[1] - b[1]).abs() < 1e-6, "session {session}, side {side}: scaled, not turned");
            assert!((b[0] - a[0] - 200.0).abs() > 1.0 || (c[1] - b[1] - 150.0).abs() > 1.0, "session {session}, side {side}: the size changes");

            let mut turned = app(session, [200.0, 150.0], 1.0);
            drag(&mut turned, beside(13.0, 32.0, 1.0)[side], [40.0, -60.0]);
            let [a, b, ..] = quad(&turned);
            assert!((a[1] - b[1]).abs() > 1.0, "session {session}, side {side}: the box turns");
            assert!(((b[0] - a[0]).hypot(b[1] - a[1]) - 200.0).abs() < 1e-3, "session {session}, side {side}: the size stays");
        }
    }
    for at in beside(0.0, 32.0, 1.0) {
        let mut moved = app(true, [200.0, 150.0], 1.0);
        drag(&mut moved, at, [40.0, 0.0]);
        for (corner, from) in quad(&moved).into_iter().zip([[200.0, 200.0], [400.0, 200.0], [400.0, 350.0], [200.0, 350.0]]) {
            assert!((corner[0] - from[0] - 40.0).abs() < 1e-3 && (corner[1] - from[1]).abs() < 1e-3, "{at:?}: the box moves, got {corner:?}");
        }
    }
}

/// The middle handle's zone inside the box is one only the measured zones have.
#[test]
fn a_drag_from_inside_a_middle_handle_goes_on_when_the_box_gets_too_small_for_the_zones() {
    for session in [true, false] {
        let mut app = app(session, [200.0, 150.0], 1.0);
        app.ui.tool_options.transform.aspect_linked = false;
        testing::press(&mut app, [394.0, 275.0], Modifiers::NONE);
        let mut last = 200.0;
        for x in [330.0, 235.0, 220.0] {
            testing::move_to(&mut app, [x, 275.0], Modifiers::NONE);
            let [a, b, ..] = quad(&app);
            assert!(b[0] - a[0] < last - 5.0, "session {session}: the edge follows to {x}");
            last = b[0] - a[0];
        }
        testing::release(&mut app, [220.0, 275.0], Modifiers::NONE);
        assert!(last < 47.0, "session {session}: smaller than the zones need");
    }
}

#[test]
fn a_small_box_keeps_its_zones() {
    let mut app = app(true, [30.0, 30.0], 1.0);
    // Below the box, off the middle handle: the shared band ends at 11.
    assert_eq!(zone(&mut app, [215.0, 240.0]), Zone::Edge);
    assert_eq!(zone(&mut app, [215.0, 242.0]), Zone::Rotate);
}

/// The zones were measured on a rectangle: a turned one has them too, by its own sides, a skewed or distorted box not.
#[test]
fn only_a_rectangular_session_box_takes_the_measured_zones() {
    let view = CanvasView::new(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 550.0)), Point::new(300.0, 275.0), 1.0);
    let measured = |corners: [[f64; 2]; 4], degrees: f64| {
        let turn = Affine::rotate_about(degrees.to_radians(), Point::new(300.0, 275.0));
        session_bands(&view, corners.map(|[x, y]| turn * Point::new(x, y)), 1.0).is_some()
    };
    let [left, top, right, bottom] = BOX;
    let upright = [[left, top], [right, top], [right, bottom], [left, bottom]];
    let mirrored = [[right, top], [left, top], [left, bottom], [right, bottom]];
    let thin = [[left, top], [right, top], [right, top + 20.0], [left, top + 20.0]];
    let skewed = [[left + 40.0, top], [right + 40.0, top], [right, bottom], [left, bottom]];
    let distorted = [[left, top], [right, top], [right, bottom - 60.0], [left, bottom]];
    for degrees in [0.0, 30.0] {
        assert!(measured(upright, degrees) && measured(mirrored, degrees), "{degrees}");
        for (name, corners) in [("thin", thin), ("skewed", skewed), ("distorted", distorted)] {
            assert!(!measured(corners, degrees), "{name}, turned {degrees}");
        }
    }
}
