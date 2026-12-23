//! #26308: dragging the chip picker's grip, past the window's edge and back to its smallest, keeps every rect finite
//! (egui asserted on a NaN rect) and the size it is left at comes back on reopen. #26408: its right edge widens it.

use egui::accesskit::Role;
use egui::{Rect, vec2};

use super::rig::{Rig, bar, drag, open_chip, picker_open, rect_of};
use crate::state::Tool;

/// The chip's popover.
fn popover(h: &Rig) -> Rect {
    rect_of(h, Role::Dialog, "Brush Preset picker").expect("the picker")
}

/// Drags the popover's bottom edge, its grip while it hangs under the chip, by `dy`.
fn drag_bottom(h: &mut Rig, dy: f32) -> Rect {
    let edge = popover(h).center_bottom() - vec2(0.0, 1.0);
    drag(h, edge, edge + vec2(0.0, dy));
    let rect = popover(h);
    assert!(rect.is_finite(), "{rect:?}");
    rect
}

#[test]
fn dragging_the_chip_pickers_grip_keeps_it_finite_and_remembers_the_size() {
    let mut h = bar(Tool::Brush);
    open_chip(&mut h);
    let before = popover(&h);
    let grown = drag_bottom(&mut h, 120.0);
    assert!(grown.height() > before.height(), "{before:?} -> {grown:?}");
    let past = drag_bottom(&mut h, 4000.0);
    assert!(past.height() >= grown.height(), "{grown:?} -> {past:?}");
    let shrunk = drag_bottom(&mut h, -4000.0);
    assert!(shrunk.height() < past.height(), "{past:?} -> {shrunk:?}");
    let left = drag_bottom(&mut h, 80.0);
    // Closed and opened again, it has the size it was left at.
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(!picker_open(&h), "Escape closes the picker");
    open_chip(&mut h);
    let again = popover(&h);
    assert!((again.size() - left.size()).length() < 1.0, "{left:?} reopened as {again:?}");
}

#[test]
fn the_chip_pickers_right_edge_widens_it_and_it_reopens_centred_on_the_chip() {
    let mut h = bar(Tool::Brush);
    let chip = rect_of(&h, Role::ComboBox, "Brush Preset picker").expect("the chip");
    open_chip(&mut h);
    let before = popover(&h);
    let edge = before.right_center() - vec2(1.0, 0.0);
    drag(&mut h, edge, edge + vec2(160.0, 0.0));
    let wider = popover(&h);
    assert!(wider.width() > before.width() + 100.0, "the right edge widens it: {before:?} -> {wider:?}");
    assert!((wider.left() - before.left()).abs() < 1.0, "the left edge stays while it widens: {before:?} -> {wider:?}");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    open_chip(&mut h);
    let again = popover(&h);
    assert!((again.width() - wider.width()).abs() < 1.0, "it reopens at the new width: {wider:?} -> {again:?}");
    // Centred on the chip, kept inside the window where the chip is near its edge.
    let viewport = h.ctx.viewport_rect();
    let centred = (chip.center().x - again.width() / 2.0).clamp(viewport.left(), viewport.right() - again.width());
    assert!((again.left() - centred).abs() < 2.0, "it reopens centred on the chip: {again:?} under {chip:?}");
}
