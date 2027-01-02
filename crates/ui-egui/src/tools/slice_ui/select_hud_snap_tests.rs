//! A Slice Select drag of a slice handle snaps to the other user slices' edges under View › Snap To › Slices, and the
//! dragged slice is no snap target for itself (#26588).

use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use serde_json::json;

use super::*;
use crate::alt_click_tests::{click, harness};
use crate::menus::view_cmds::SnapTo;

/// The issue's document: 600 x 400 with user slices A, B and C ([x, y, w, h]) under Slice Select at 100 %, with View ›
/// Snap `snap`, only Snap To › Slices checked and View › Show › Slices on. Returns the harness and A's id.
fn board(snap: bool) -> (Harness<'static, Box<PhotocraftApp>>, u32) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 600, "height": 400})).unwrap();
    let a = app.run("slice.new", json!({"rect": [100, 100, 150, 100]})).unwrap()["slice"].as_u64().unwrap() as u32;
    app.run("slice.new", json!({"rect": [300, 50, 150, 100]})).unwrap();
    app.run("slice.new", json!({"rect": [350, 250, 150, 100]})).unwrap();
    app.ui.tool = Tool::SliceSelect;
    app.ui.view.snap_to = SnapTo { guides: false, grid: false, layers: false, slices: true, document_bounds: false };
    app.ui.view.extras = true;
    app.ui.view.show.slices = true;
    app.ui.extras.snap = snap;
    let mut h = harness(app);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [300.0, 200.0];
    v.clear_pending();
    h.run_steps(2);
    (h, a)
}

/// A drag between document points, in eight pointer moves, with no modifier held.
fn drag(h: &mut Harness<'static, Box<PhotocraftApp>>, from: [f64; 2], to: [f64; 2]) {
    let screen = |h: &Harness<'static, Box<PhotocraftApp>>, p: [f64; 2]| crate::canvas::testing::to_screen(h.state(), p);
    let start = screen(h, from);
    h.event(egui::Event::PointerMoved(start));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for i in 1..=8 {
        let t = f64::from(i) / 8.0;
        let q = screen(h, [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t]);
        h.event(egui::Event::PointerMoved(q));
        h.run_steps(1);
    }
    let end = screen(h, to);
    h.event(egui::Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

/// Selects A with a click, then drags its handle at `from` by `by`; A's stored rectangle afterwards, as
/// [left, top, right, bottom].
fn drag_a_handle(snap: bool, from: [f64; 2], by: [f64; 2]) -> [i32; 4] {
    let (mut h, a) = board(snap);
    click(&mut h, 175.0, 150.0, Modifiers::NONE);
    assert_eq!(selected_target(h.state()), Some(SliceTarget::Stored(a)), "the click selects A");
    drag(&mut h, from, [from[0] + by[0], from[1] + by[1]]);
    let r = h.state().session.active().unwrap().doc.slices.get(a).unwrap().rect;
    [r.x0, r.y0, r.x1, r.y1]
}

#[test]
fn a_dragged_handle_snaps_to_another_slices_edge_only_with_snap_on() {
    // A's bottom-right handle by (+43, +17): its right edge comes to 293, 7 px short of B's left edge at 300.
    let off = drag_a_handle(false, [250.0, 200.0], [43.0, 17.0]);
    assert_eq!(off, [100, 100, 293, 217], "with View › Snap off the handle follows the pointer");
    let on = drag_a_handle(true, [250.0, 200.0], [43.0, 17.0]);
    assert_eq!(on[2], 300, "with View › Snap on the right edge snaps to B's left edge: {on:?}");
    assert_eq!((on[0], on[1], on[3]), (100, 100, 217), "the other edges stay where the drag put them: {on:?}");
}

#[test]
fn the_dragged_slice_is_no_snap_target_for_itself() {
    // A's right-edge handle by +4: only A's own right edge at 250 is near enough to pull it back.
    let r = drag_a_handle(true, [250.0, 150.0], [4.0, 0.0]);
    assert!(r[2] > 250, "the right edge moves past where it started instead of snapping back to it: {r:?}");
}
