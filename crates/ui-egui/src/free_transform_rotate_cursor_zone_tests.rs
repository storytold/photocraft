//! #19616: outside the Free Transform box the rotate pointer shows within 200 screen points of the box's upright
//! screen bounds (per axis, a rectangle with square corners), the plain arrow beyond, and at any distance while Ctrl
//! or Shift is held. Measured on a 200x150 box at 100 %: rotate at 190-200 points beside a side, the arrow at 205-210;
//! diagonally rotate at dx 190 / dy 178, the arrow at dx 205 / dy 203; beside a corner the arrow at dx 210 / dy 88.
//! Driven through real egui input on the whole app.

use craft::behavior::kurbo::Point;
use craft::behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor};
use egui::{Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 1000x800 document whose one layer holds a red 200x150 rectangle in its middle, Free Transform open on it at
/// `zoom`, the view centred on the document.
fn started(zoom: f32) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 400, "y": 325, "width": 200, "height": 150})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.panels.context_task_bar = false;
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(vec2(2600.0, 1600.0))
        .with_max_steps(64)
        .with_step_dt(1.0 / 60.0)
        .build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            app
        });
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = zoom;
    v.center = [500.0, 400.0];
    v.clear_pending();
    h.run_steps(2);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(3);
    let rect = h.state().ui.transform.as_ref().expect("Free Transform opened").rect_array();
    assert_eq!(rect, [400.0, 325.0, 600.0, 475.0], "the box frames the rectangle");
    h
}

/// The upright screen bounds of the box's corners: (min, max).
fn bounds(h: &H) -> (Pos2, Pos2) {
    let view = crate::canvas::active_view(h.state()).expect("a canvas is shown");
    let corners = h.state().ui.transform.as_ref().unwrap().quad_array().map(|[x, y]| view.to_screen(Point::new(x, y)));
    let min = corners.iter().fold(Pos2::new(f32::MAX, f32::MAX), |a, c| a.min(*c));
    let max = corners.iter().fold(Pos2::new(f32::MIN, f32::MIN), |a, c| a.max(*c));
    (min, max)
}

/// The pointer the app shows with the pointer at `at` and `mods` held.
fn cursor_at(h: &mut H, at: Pos2, mods: Modifiers) -> Option<Cursor> {
    let view = crate::canvas::active_view(h.state()).unwrap();
    assert!(view.rect.contains(at), "the point must be on the canvas: {at:?}, {:?}", view.rect);
    h.event(egui::Event::ModifiersChanged(mods));
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(2);
    craft::ui::runtime::cursor::current(&h.ctx)
}

fn turns(cursor: &Option<Cursor>) -> bool {
    matches!(cursor, Some(Cursor::Painted(PaintedCursor::Turn { .. })))
}

const ARROW: Option<Cursor> = Some(Cursor::System(CursorIcon::Default));

/// Right of the box's bounds by `dx` and below their bottom edge by `dy` (negative: inside along that axis).
fn from_lower_right(h: &H, dx: f32, dy: f32) -> Pos2 {
    let (_, max) = bounds(h);
    Pos2::new(max.x + dx, max.y + dy)
}

#[test]
fn the_rotate_pointer_reaches_200_points_from_the_upright_bounds_with_square_corners() {
    let mut h = started(1.0);
    let (min, max) = bounds(&h);
    let mid = Pos2::new((min.x + max.x) / 2.0, (min.y + max.y) / 2.0);
    let sides = [
        ("right", Pos2::new(max.x + 190.0, mid.y), Pos2::new(max.x + 210.0, mid.y)),
        ("left", Pos2::new(min.x - 190.0, mid.y), Pos2::new(min.x - 210.0, mid.y)),
        ("below", Pos2::new(mid.x, max.y + 190.0), Pos2::new(mid.x, max.y + 210.0)),
        ("above", Pos2::new(mid.x, min.y - 190.0), Pos2::new(mid.x, min.y - 210.0)),
        // Diagonally: per-axis distance, so 262 points in a straight line still turns.
        ("diagonal", from_lower_right(&h, 190.0, 178.0), from_lower_right(&h, 205.0, 203.0)),
    ];
    for (side, near, far) in sides {
        let shown = cursor_at(&mut h, near, Modifiers::NONE);
        assert!(turns(&shown), "{side}: within 200 points the rotate pointer shows, got {shown:?}");
        assert_eq!(cursor_at(&mut h, far, Modifiers::NONE), ARROW, "{side}: past 200 points the plain arrow shows");
    }
    // Beside a corner: past the zone along one axis is past it, however near along the other.
    for (dx, dy) in [(210.0, 88.0), (70.0, 208.0)] {
        let at = from_lower_right(&h, dx, dy);
        assert_eq!(cursor_at(&mut h, at, Modifiers::NONE), ARROW, "dx {dx} / dy {dy}");
    }
}

#[test]
fn the_reach_is_in_screen_points_at_any_zoom() {
    let mut h = started(2.0 / 3.0);
    let (min, max) = bounds(&h);
    let y = (min.y + max.y) / 2.0;
    assert!(max.x - min.x < 150.0, "the box is drawn smaller than at 100 %");
    let shown = cursor_at(&mut h, Pos2::new(max.x + 195.0, y), Modifiers::NONE);
    assert!(turns(&shown), "195 points beside the zoomed-out box: {shown:?}");
    assert_eq!(cursor_at(&mut h, Pos2::new(max.x + 210.0, y), Modifiers::NONE), ARROW);
}

#[test]
fn a_turned_box_is_measured_from_the_upright_bounds_of_its_screen_corners() {
    let mut h = started(1.0);
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.turned_about_pivot(18.4_f64.to_radians()));
    h.run_steps(3);
    // Near the bounds' corner but far from the turned outline: still the rotate pointer.
    let (near, far) = (from_lower_right(&h, 195.0, 195.0), from_lower_right(&h, 210.0, -20.0));
    let shown = cursor_at(&mut h, near, Modifiers::NONE);
    assert!(turns(&shown), "195 points past the bounds' corner on both axes: {shown:?}");
    assert_eq!(cursor_at(&mut h, far, Modifiers::NONE), ARROW);
}

#[test]
fn ctrl_or_shift_extend_the_rotate_pointer_and_letting_go_brings_the_arrow_back() {
    let mut h = started(1.0);
    let far = from_lower_right(&h, 450.0, -75.0);
    assert_eq!(cursor_at(&mut h, far, Modifiers::NONE), ARROW);
    for (name, mods) in [("Ctrl", Modifiers::COMMAND), ("Shift", Modifiers::SHIFT)] {
        let shown = cursor_at(&mut h, far, mods);
        assert!(turns(&shown), "{name} held 450 points away: the rotate pointer, got {shown:?}");
        // Letting go without moving the pointer.
        h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
        h.run_steps(2);
        assert_eq!(craft::ui::runtime::cursor::current(&h.ctx), ARROW, "{name} let go: the arrow is back");
    }
}

#[test]
fn alt_keeps_the_reference_point_pointer_beyond_the_zone() {
    let mut h = started(1.0);
    let target = Some(Cursor::from(PaintedCursor::badged(CursorIcon::Default, CursorBadge::Target)));
    for dx in [150.0, 450.0] {
        let at = from_lower_right(&h, dx, -75.0);
        assert_eq!(cursor_at(&mut h, at, Modifiers::ALT), target, "Alt at {dx} points");
    }
}
