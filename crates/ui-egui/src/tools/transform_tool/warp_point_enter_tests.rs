//! #15605: a dragged warp point kept Enter for itself, so the warp could not be applied from the keyboard. Driven
//! through the window with pointer and key events.

use super::*;
use crate::canvas::document_display::active_view;

/// Whether the layer shows the blue mark, not its red, at `at`.
fn blue_at(app: &PhotocraftApp, at: Point) -> bool {
    let st = app.session.active().unwrap();
    let mut p = [0.0f32; 4];
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_pixel(at.x as i32, at.y as i32, &mut p);
    p[2] > 0.9 && p[0] < 0.1 && p[3] > 0.9
}

/// Drags the point `(column, row)` of a `size` x `size` grid, with a blue mark at it on the red layer, and presses Enter
/// once: the layer then has the mark where the point went.
fn drag_and_enter(size: usize, column: usize, row: usize) {
    let mut app = app_with_square(640, photocraft_geom::Rect::new(80, 80, 560, 560));
    let cell = 480 / size as i32;
    let (x, y) = (80 + cell * column as i32, 80 + cell * row as i32);
    app.session
        .edit("paint", |doc, a| {
            let mark = photocraft_geom::Rect::new((x - 12).max(80), (y - 12).max(80), x + 12, y + 12);
            doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(mark, &[0.0, 0.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    let ctx = app.ctx().clone();
    begin_warp(&mut app, &ctx).unwrap();
    let mut h = harness(app, egui::vec2(1400.0, 900.0));
    h.run_steps(3);
    if size > 1 {
        crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.warpGrid", json!({"size": size})).unwrap();
        h.run_steps(3);
    }
    let steps = |h: &Harness| h.state().session.active().unwrap().history.past_len();
    let before = (steps(&h), session_warp(h.state()).mesh.clone());

    let from = active_view(h.state()).unwrap().to_screen(before.1.point(3 * column, 3 * row));
    h.hover_at(from);
    h.run_steps(1);
    h.drag_at(from);
    h.run_steps(1);
    for i in 1..=4 {
        h.hover_at(from + egui::vec2(24.0, 16.0) * (i as f32 / 4.0));
        h.run_steps(1);
    }
    h.drop_at(from + egui::vec2(24.0, 16.0));
    h.run_steps(3);
    // A little inside the layer from the moved point, so a corner's mark covers it too.
    let moved = session_warp(h.state()).mesh.point(3 * column, 3 * row) + Vec2::new(4.0, 4.0);
    assert!(!blue_at(h.state(), moved), "the point was dragged off its mark");

    h.key_press(egui::Key::Enter);
    h.run_steps(8);
    assert!(h.state().ui.transform.is_none(), "one Enter applies the warp");
    assert_eq!(steps(&h), before.0 + 1, "as one step");
    assert!(blue_at(h.state(), moved), "the layer is warped as the point was dragged");
}

#[test]
fn enter_applies_the_warp_after_a_corner_drag() {
    drag_and_enter(1, 0, 0);
}

#[test]
fn enter_applies_the_warp_after_an_interior_point_drag() {
    drag_and_enter(3, 1, 1);
}
