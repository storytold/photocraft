//! #28381: Convert Warp Anchor Point is enabled with a split point picked and makes it a corner, whose handles move
//! alone, or smooth again, with its handles on one line. Driven through the window with pointer events.

use egui::{Modifiers, vec2};
use egui_kittest::kittest::NodeT;

use super::*;
use crate::canvas::document_display::active_view;
use crate::canvas_tool_menu::tests::{menu_row, right_click};

const CONVERT: &str = "edit.transform.convertWarpAnchorPoint";
/// The inner split point of a 2 × 2 grid and its left and right handles.
const CENTRE: usize = 24;
const LEFT: usize = 23;
const RIGHT: usize = 25;
/// Its upper and lower handles.
const UP: usize = 17;
const DOWN: usize = 31;

/// Warp open on a red square with a 2 × 2 grid.
fn warping() -> Harness {
    warping_target(None)
}

fn warping_target(channel: Option<&str>) -> Harness {
    let mut app = app_with_square(640, photocraft_geom::Rect::new(80, 80, 560, 560));
    if let Some(channel) = channel {
        app.run("channel.target", json!({"channel":channel})).unwrap();
    }
    let ctx = app.ctx().clone();
    begin_warp(&mut app, &ctx).unwrap();
    let mut h = harness(app, vec2(1400.0, 1200.0));
    h.run_steps(3);
    invoke(&mut h, "edit.transform.warpGrid", json!({"size": 2}));
    h
}

fn invoke(h: &mut Harness, command: &str, params: serde_json::Value) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, params).unwrap();
    h.run_steps(3);
}

fn on_screen(h: &Harness, index: usize) -> egui::Pos2 {
    active_view(h.state()).unwrap().to_screen(warp_mesh(h.state()).points[index])
}

/// Drags control point `index` by `by` screen points; no move is a click, which picks it.
fn drag(h: &mut Harness, index: usize, by: egui::Vec2) {
    let from = on_screen(h, index);
    drag_from(h, from, by);
}

fn drag_from(h: &mut Harness, from: egui::Pos2, by: egui::Vec2) {
    h.hover_at(from);
    h.run_steps(1);
    h.drag_at(from);
    h.run_steps(1);
    if by != egui::Vec2::ZERO {
        for k in 1..=4 {
            h.hover_at(from + by * (k as f32 / 4.0));
            h.run_steps(1);
        }
    }
    h.drop_at(from + by);
    h.run_steps(2);
}

fn pick(h: &mut Harness, index: usize) {
    drag(h, index, egui::Vec2::ZERO);
}

/// Edit › Transform's row as the menu shows it.
fn enabled(h: &mut Harness) -> bool {
    let ctx = h.ctx.clone();
    let model = crate::menus::model(h.state_mut(), &ctx);
    crate::menus::row(model.rows(), CONVERT).expect("Convert Warp Anchor Point is in the menu").enabled
}

/// Handle `index` as seen from the inner split point.
fn handle(h: &Harness, index: usize) -> Vec2 {
    let mesh = warp_mesh(h.state());
    mesh.points[index] - mesh.points[CENTRE]
}

fn on_one_line(a: Vec2, b: Vec2) -> bool {
    a.cross(b).abs() < 1e-6 * a.hypot() * b.hypot() && a.dot(b) < 0.0
}

#[test]
fn it_is_enabled_with_an_interior_or_edge_split_point_picked() {
    let mut h = warping();
    assert!(!enabled(&mut h), "greyed with no point picked");
    for (index, want, what) in
        [(CENTRE, true, "the inner split point"), (0, false, "a corner"), (3, true, "a split point on the edge"), (48, false, "a corner")]
    {
        pick(&mut h, index);
        assert_eq!(enabled(&mut h), want, "{what}");
    }
    invoke(&mut h, "edit.transform.warpGrid", json!({"size": "default"}));
    pick(&mut h, 0);
    assert!(!enabled(&mut h), "a corner of the Default grid");
}

#[test]
fn a_picked_point_becomes_a_corner_from_the_right_click_menu_and_smooth_again() {
    let mut h = warping();
    let steps = h.state().session.active().unwrap().history.past_len();
    // Smooth, as every split point is at first: the other three handles turn with the right one (#28872).
    drag(&mut h, RIGHT, vec2(0.0, -30.0));
    assert!(handle(&h, RIGHT).y < -1.0 && handle(&h, LEFT).y > 1.0, "the pair turned");
    assert!(on_one_line(handle(&h, LEFT), handle(&h, RIGHT)));
    assert!(on_one_line(handle(&h, UP), handle(&h, DOWN)));
    assert!(handle(&h, UP).x < -1.0, "the crossing line turned the same way");

    pick(&mut h, CENTRE);
    let smooth = session_warp(h.state()).warp.clone();
    let ctx = h.ctx.clone();
    assert!(crate::menus::invoke(h.state_mut(), &ctx, CONVERT, json!({"at": "here"})).is_err());
    assert_eq!(session_warp(h.state()).warp, smooth, "a bad `at` doesn't fall back to the picked point");
    let at = on_screen(&h, 0).lerp(on_screen(&h, CENTRE), 0.5);
    right_click(&mut h, at, Modifiers::NONE);
    h.run_steps(2);
    let row = menu_row(&h, "Convert Warp Anchor Point").expect("in the Warp menu");
    assert!(!row.accesskit_node().is_disabled());
    row.click();
    h.run_steps(4);
    let corner = session_warp(h.state()).warp.clone();
    assert!(corner.is_corner(CENTRE));
    assert_eq!(corner.mesh, smooth.mesh, "smooth to corner moves nothing");

    // A corner: only the right part follows, and the drag keeps the point a corner.
    let before = warp_mesh(h.state());
    drag(&mut h, RIGHT, vec2(0.0, -40.0));
    let after = warp_mesh(h.state());
    assert_ne!(after.points[RIGHT], before.points[RIGHT]);
    for j in 0..before.height() {
        for i in 0..=3 {
            assert_eq!(after.point(i, j), before.point(i, j), "({i}, {j}), left of or on the split line");
        }
    }
    assert!(session_warp(h.state()).warp.is_corner(CENTRE));
    assert!(!on_one_line(handle(&h, LEFT), handle(&h, RIGHT)));

    // Smooth again: on one line, in one undo step.
    pick(&mut h, CENTRE);
    let kinked = session_warp(h.state()).warp.clone();
    invoke(&mut h, CONVERT, json!({}));
    let back = session_warp(h.state()).warp.clone();
    assert!(!back.is_corner(CENTRE));
    assert!(on_one_line(handle(&h, LEFT), handle(&h, RIGHT)));
    invoke(&mut h, "edit.undo", json!({}));
    assert_eq!(session_warp(h.state()).warp, kinked);
    invoke(&mut h, "edit.redo", json!({}));
    assert_eq!(session_warp(h.state()).warp, back);

    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "all of it is the open warp's");
    commit(h.state_mut());
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps + 1, "and one step in the document");
}

#[test]
fn an_isolated_channel_can_convert_a_picked_anchor_without_changing_the_document() {
    let mut h = warping_target(Some("red"));
    let before = h.state().session.active().unwrap().doc.clone();
    assert!(!enabled(&mut h), "nothing picked");
    pick(&mut h, CENTRE);
    assert!(enabled(&mut h), "a split point is picked");
    invoke(&mut h, CONVERT, json!({}));
    assert!(session_warp(h.state()).warp.is_corner(CENTRE));
    assert!(photocraft_engine::channel_transform::locked(&h.state().session));
    assert!(Arc::ptr_eq(&before, &h.state().session.active().unwrap().doc));
}

#[test]
fn a_warp_moved_with_the_arrow_keys_keeps_a_corner() {
    let mut h = warping();
    drag(&mut h, CENTRE, vec2(20.0, 10.0));
    invoke(&mut h, CONVERT, json!({}));
    let before = warp_mesh(h.state());
    super::super::nudge_warp(h.state_mut(), Vec2::new(10.0, 0.0), 1.0);
    h.run_steps(2);
    assert_ne!(warp_mesh(h.state()).points[CENTRE], before.points[CENTRE], "the warp moved");
    assert!(session_warp(h.state()).applied().is_corner(CENTRE), "what is committed and held under a box mode");
    // A handle of the moved warp still moves alone.
    let left = handle(&h, LEFT);
    drag(&mut h, RIGHT, vec2(0.0, -40.0));
    assert!((handle(&h, LEFT) - left).hypot() < 1e-6);
    assert!(session_warp(h.state()).applied().is_corner(CENTRE));
}

#[test]
fn a_box_moved_in_a_box_mode_keeps_a_corner() {
    let mut h = warping();
    drag(&mut h, CENTRE, vec2(20.0, 10.0));
    invoke(&mut h, CONVERT, json!({}));
    let before = session_warp(h.state()).warp.clone();
    assert!(before.is_corner(CENTRE));
    let inside = on_screen(&h, 0).lerp(on_screen(&h, CENTRE), 0.5);
    invoke(&mut h, "edit.transform.scale", json!({}));
    drag_from(&mut h, inside, vec2(40.0, 0.0));
    let ctx = h.ctx.clone();
    enter_warp(h.state_mut(), &ctx).unwrap();
    h.run_steps(2);
    let after = session_warp(h.state()).warp.clone();
    assert_ne!(after.mesh, before.mesh, "the warp moved with the box");
    assert!(after.is_corner(CENTRE));
}
