//! #28591: a fresh Warp shows the eight edge handles of its Default grid with no pointer near them; a preset style's
//! grid shows none.

use super::*;
use crate::canvas::document_display::active_view;

/// How many handles of the open warp's mesh have a round point drawn on them.
fn handles_shown(h: &Harness) -> usize {
    let view = active_view(h.state()).unwrap();
    let mesh = &session_warp(h.state()).mesh;
    let shapes = &h.output().shapes;
    let round_at = |at: egui::Pos2| shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Circle(c) if c.center.distance(at) < 1.0));
    let anchors = (0..mesh.points.len()).filter(|&index| mesh.anchor_of(index) == Some(index));
    let handles = anchors.flat_map(|anchor| mesh.handles(anchor));
    handles.filter(|&(index, _)| round_at(view.to_screen(mesh.points[index]))).count()
}

#[test]
fn a_fresh_warp_shows_its_edge_handles_without_hovering() {
    let mut h = harness(app_with_square(640, photocraft_geom::Rect::new(80, 80, 560, 560)), egui::vec2(1400.0, 900.0));
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.warp", json!({})).unwrap();
    h.run_steps(3);
    assert!(h.ctx.input(|i| i.pointer.hover_pos()).is_none(), "no pointer over the window");
    assert_eq!(handles_shown(&h), 8, "both handles of all four corners");

    let b = rect_of(open(h.state()));
    set_warp(h.state_mut(), Warp::preset(WarpStyle::Arc, 50.0, b));
    h.run_steps(3);
    assert_eq!(handles_shown(&h), 0, "a preset style's grid has none");
}
