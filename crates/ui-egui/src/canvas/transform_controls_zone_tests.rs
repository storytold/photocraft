//! #16820: the Move controls' measured bands, through the native canvas pointer route.

use super::*;
use crate::canvas::testing;
use craft::behavior::{Cursor, CursorIcon, PaintedCursor};
use egui::Modifiers;
use serde_json::json;

fn app(size: [i32; 2], zoom: f32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 600, "height": 400, "background": "transparent"})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [100, 100, size[0], size[1]], "fill": "#ff0000"})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    app.ui.tool_options.move_auto_select = false;
    app.ui.panels.context_task_bar = false;
    app.ui.extras.snap = false;
    app.sync_views();
    app.ui.views[0].zoom = zoom;
    app.ui.views[0].clear_pending();
    testing::shown(&mut app);
    app
}

fn hover(app: &mut PhotocraftApp, at: [f64; 2]) -> Cursor {
    testing::move_to(app, at, Modifiers::NONE);
    craft::ui::runtime::cursor::current(app.ctx()).expect("the canvas supplies a pointer cursor")
}

fn drag(app: &mut PhotocraftApp, at: [f64; 2]) {
    use crate::canvas::{ToolEvent, tool_event};
    tool_event(app, ToolEvent::Down { x: at[0], y: at[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: at[0] + 9.0, y: at[1] + 13.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: at[0] + 9.0, y: at[1] + 13.0 }, Modifiers::NONE);
}

#[test]
fn every_edge_resizes_from_inside_and_outside_with_a_matching_press() {
    // Off the middle handles, on both halves of each edge and on opposite sides.
    for (at, expected) in [
        ([150.0, 90.0], CursorIcon::ResizeVertical),
        ([250.0, 110.0], CursorIcon::ResizeVertical),
        ([150.0, 210.0], CursorIcon::ResizeVertical),
        ([250.0, 230.0], CursorIcon::ResizeVertical),
        ([90.0, 130.0], CursorIcon::ResizeHorizontal),
        ([110.0, 190.0], CursorIcon::ResizeHorizontal),
        ([290.0, 130.0], CursorIcon::ResizeHorizontal),
        ([310.0, 190.0], CursorIcon::ResizeHorizontal),
    ] {
        let mut app = app([200, 120], 1.0);
        assert_eq!(hover(&mut app, at), Cursor::System(expected), "{at:?}");
        drag(&mut app, at);
        let t = app.ui.transform.as_ref().expect("the resize cursor starts a transform");
        let q = t.quad_array();
        assert!((q[1][1] - q[0][1]).abs() < 1e-6 && (q[3][0] - q[0][0]).abs() < 1e-6, "edge resize does not rotate");
        assert!((q[1][0] - q[0][0] - 200.0).abs() > 1.0 || (q[3][1] - q[0][1] - 120.0).abs() > 1.0, "the press actually resized");
    }
}

#[test]
fn opposite_corners_switch_from_diagonal_to_edge_at_the_same_integer_offsets() {
    for (corner, outward, diagonal) in [
        ([100.0, 100.0], [-1.0, -1.0], CursorIcon::ResizeNwSe),
        ([300.0, 100.0], [1.0, -1.0], CursorIcon::ResizeNeSw),
        ([300.0, 220.0], [1.0, 1.0], CursorIcon::ResizeNwSe),
        ([100.0, 220.0], [-1.0, 1.0], CursorIcon::ResizeNeSw),
    ] {
        for distance in [0.0, 7.0, 8.0, 10.0] {
            let mut app = app([200, 120], 1.0);
            let at = [corner[0] + outward[0] * distance, corner[1] + outward[1] * distance];
            let cursor = hover(&mut app, at);
            if distance <= 7.0 {
                assert_eq!(cursor, Cursor::System(diagonal), "{at:?}");
            } else {
                assert!(matches!(cursor, Cursor::System(CursorIcon::ResizeHorizontal | CursorIcon::ResizeVertical)), "{at:?}: {cursor:?}");
            }
            drag(&mut app, at);
            let q = app.ui.transform.as_ref().expect("corner and edge cursors start resizing").quad_array();
            assert!((q[1][1] - q[0][1]).abs() < 1e-6 && (q[3][0] - q[0][0]).abs() < 1e-6, "{at:?}: resize does not rotate");
            assert!((q[1][0] - q[0][0] - 200.0).abs() > 1.0 || (q[3][1] - q[0][1] - 120.0).abs() > 1.0);
        }
    }
}

#[test]
fn rotation_fills_all_sides_and_corners_and_the_press_rotates() {
    for (edge, outward) in [
        ([200.0, 100.0], [0.0, -1.0]),
        ([300.0, 160.0], [1.0, 0.0]),
        ([200.0, 220.0], [0.0, 1.0]),
        ([100.0, 160.0], [-1.0, 0.0]),
        ([100.0, 100.0], [-1.0, -1.0]),
        ([300.0, 100.0], [1.0, -1.0]),
        ([300.0, 220.0], [1.0, 1.0]),
        ([100.0, 220.0], [-1.0, 1.0]),
    ] {
        for distance in [11.0, 23.0] {
            let mut app = app([200, 120], 1.0);
            let at = [edge[0] + outward[0] * distance, edge[1] + outward[1] * distance];
            let cursor = hover(&mut app, at);
            let Cursor::Painted(PaintedCursor::Turn { toward, .. }) = cursor else { panic!("{at:?}: {cursor:?}") };
            let expected = egui::vec2(-outward[0] as f32, -outward[1] as f32).normalized();
            assert!((toward - expected).length() < 1e-5, "{at:?}: oriented toward its side or corner");
            drag(&mut app, at);
            let q = app.ui.transform.as_ref().expect("the rotation cursor starts a transform").quad_array();
            assert!((q[1][1] - q[0][1]).abs() > 1.0, "{at:?}: the press rotates, rather than resizing");
        }
        let mut app = app([200, 120], 1.0);
        let at = [edge[0] + outward[0] * 24.0, edge[1] + outward[1] * 24.0];
        assert!(!matches!(hover(&mut app, at), Cursor::Painted(PaintedCursor::Turn { .. })), "{at:?}: past the rotate ring");
        drag(&mut app, at);
        assert!(app.ui.transform.is_none(), "{at:?}: the press remains Move's");
    }
}

#[test]
fn another_zoom_and_the_existing_thin_fixture_keep_legacy_zones() {
    for (size, zoom) in [([200, 120], 2.0), ([120, 6], 1.0)] {
        let mut app = app(size, zoom);
        let frame = frame(&app).unwrap();
        assert!(measured_bands(&testing::view(&app).unwrap(), frame, app.ctx().pixels_per_point()).is_none());
        // #15351's legacy corner-band press remains a rotation, even on the thin box.
        let at = [90.0, 90.0];
        if zoom == 1.0 {
            assert!(matches!(hover(&mut app, at), Cursor::Painted(PaintedCursor::Turn { .. })));
            drag(&mut app, at);
            let q = app.ui.transform.as_ref().unwrap().quad_array();
            assert!((q[1][1] - q[0][1]).abs() > 1.0);
        } else {
            // The middle of a side has no rotate band in the legacy geometry.
            let at = [200.0, 90.0];
            assert!(!matches!(hover(&mut app, at), Cursor::Painted(PaintedCursor::Turn { .. })));
            drag(&mut app, at);
            assert!(app.ui.transform.is_none());
        }
    }
}

#[test]
fn measured_pixel_distances_scale_with_display_density() {
    let app = app([200, 120], 1.0);
    let frame = frame(&app).unwrap();
    let mut view = testing::view(&app).unwrap();
    view.zoom = 0.5;
    assert_eq!(measured_bands(&view, frame, 2.0).unwrap(), [5.25, 5.25, 3.75, 11.75]);
    assert!(measured_bands(&view, frame, 0.0).is_none());
}
