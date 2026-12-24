//! #23923: a tool that scrolls on hover (an open Polygonal Lasso outline) keeps scrolling while the pointer is over the
//! canvas's scroll bars. The bars take the hover, so the tool host sees no pointer there and its edge scroll would
//! stop between the picture's edge band and the pointer leaving the canvas.

use craft::ui::canvas::{Autoscroll, CoveredEdges};

/// The screen points to scroll in a pass of `dt` seconds with the pointer at `pos` over the strip `covered` that the
/// scroll bars take along the edges of `rect`, at the speed the host gives a pointer past the edge: the distance into
/// the edge band (`band` points deep) counts as the distance past it. `None` when the pointer is not over the bars.
pub(super) fn step(rect: egui::Rect, covered: CoveredEdges, band: f32, pos: egui::Pos2, dt: f32) -> Option<egui::Vec2> {
    let over_bars = pos.x < rect.left() + covered.left
        || pos.x > rect.right() - covered.right
        || pos.y < rect.top() + covered.top
        || pos.y > rect.bottom() - covered.bottom;
    if !rect.contains(pos) || !over_bars || !dt.is_finite() || dt <= 0.0 {
        return None;
    }
    let past = pos - rect.shrink(band.min(rect.width().min(rect.height()) / 4.0)).clamp(pos);
    let axis = |d: f32| if d == 0.0 { 0.0 } else { d.signum() * (Autoscroll::MIN_SPEED + Autoscroll::GAIN * d.abs()).min(Autoscroll::MAX_SPEED) * dt };
    let step = egui::vec2(axis(past.x), axis(past.y));
    (step != egui::Vec2::ZERO).then_some(step)
}
