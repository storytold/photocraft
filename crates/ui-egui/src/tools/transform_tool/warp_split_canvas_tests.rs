//! Splits made on the canvas on Warp's Default grid (#27820): an armed Split tool and a Ctrl-click add only the asked
//! lines, none at the thirds, and the new crossing point moves everything up to the outer edges.

use super::*;
use crate::canvas::document_display::active_view;
use egui::{Event, Modifiers, PointerButton};

/// Warp open on a 400 x 300 layer at (200, 150), as the issue measures it.
fn warping() -> Harness {
    let mut app = app_with_square(800, photocraft_geom::Rect::new(200, 150, 600, 450));
    let ctx = app.ctx().clone();
    begin_warp(&mut app, &ctx).unwrap();
    let mut h = harness(app, egui::vec2(1600.0, 1200.0));
    h.run_steps(4);
    h
}

/// A press at document point `from` with `modifiers` held, released at `to`.
fn drag(h: &mut Harness, from: Point, to: Point, modifiers: Modifiers) {
    let view = active_view(h.state()).unwrap();
    let (from, to) = (view.to_screen(from), view.to_screen(to));
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
    h.event(Event::ModifiersChanged(modifiers));
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(button(from, true));
    h.run_steps(1);
    if from != to {
        for t in [0.5, 1.0] {
            h.event(Event::PointerMoved(from.lerp(to, t)));
            h.run_steps(1);
        }
    }
    h.event(button(to, false));
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
}

/// A click at `at` with the `tool` armed (`None`: a Ctrl-click).
fn split_at(h: &mut Harness, tool: Option<WarpSplit>, at: Point) {
    h.state_mut().transform_preview.as_mut().unwrap().split = tool;
    h.run_steps(1);
    drag(h, at, at, if tool.is_some() { Modifiers::NONE } else { Modifiers::COMMAND | Modifiers::CTRL });
}

/// The grid's anchor columns along the top edge and rows down the left edge are at `xs` and `ys`, within a pixel or so.
fn assert_lines(h: &Harness, xs: &[f64], ys: &[f64], what: &str) {
    let mesh = warp_mesh(h.state());
    let columns: Vec<f64> = (0..=mesh.columns()).map(|i| mesh.point(3 * i, 0).x).collect();
    let rows: Vec<f64> = (0..=mesh.rows()).map(|j| mesh.point(0, 3 * j).y).collect();
    let near = |got: &[f64], want: &[f64]| got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 2.0);
    assert!(near(&columns, xs) && near(&rows, ys), "{what}: columns {columns:?}, rows {rows:?}");
}

#[test]
fn a_split_on_the_default_grid_adds_only_the_asked_lines() {
    let mut h = warping();
    split_at(&mut h, Some(WarpSplit::Vertical), Point::new(400.0, 300.0));
    assert_lines(&h, &[200.0, 400.0, 600.0], &[150.0, 450.0], "Split Vertically");

    let mut h = warping();
    split_at(&mut h, Some(WarpSplit::Horizontal), Point::new(400.0, 320.0));
    assert_lines(&h, &[200.0, 600.0], &[150.0, 320.0, 450.0], "Split Horizontally");

    let mut h = warping();
    split_at(&mut h, Some(WarpSplit::Cross), Point::new(400.0, 250.0));
    assert_lines(&h, &[200.0, 400.0, 600.0], &[150.0, 250.0, 450.0], "Split Crosswise");

    let mut h = warping();
    split_at(&mut h, None, Point::new(300.0, 230.0));
    assert_lines(&h, &[200.0, 300.0, 600.0], &[150.0, 230.0, 450.0], "Ctrl-click");
}

#[test]
fn dragging_the_new_crossing_point_moves_the_area_up_to_the_outer_edges() {
    let mut h = warping();
    split_at(&mut h, Some(WarpSplit::Cross), Point::new(400.0, 250.0));
    let before = warp_mesh(h.state());
    let crossing = before.point(3, 3);
    drag(&mut h, crossing, crossing + Vec2::new(40.0, 30.0), Modifiers::NONE);
    let after = warp_mesh(h.state());
    let moved = |s: f64, t: f64| (after.eval(s, t) - before.eval(s, t)).hypot();
    // Near each outer edge, past where the thirds' lines would have stopped the move, and not on the edges themselves.
    for (s, t) in [(0.15, 0.33), (0.85, 0.33), (0.5, 0.15), (0.5, 0.85)] {
        assert!(moved(s, t) > 0.5, "({s}, {t}) moved {}", moved(s, t));
    }
    for (s, t) in [(0.0, 0.33), (1.0, 0.33), (0.5, 0.0), (0.5, 1.0)] {
        assert!(moved(s, t) < 1e-6, "the outer edge at ({s}, {t}) stays");
    }
}
