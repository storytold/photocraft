//! #26308: dragging the chip picker's grips, past the window's edge and down to its smallest, keeps every rect finite
//! (egui asserted on a NaN rect) and the size it is left at comes back on reopen.

use egui::accesskit::Role;
use egui::{Rect, vec2};

use super::rig::{Rig, bar, drag, open_chip, picker_open, rect_of};
use crate::state::Tool;

/// The chip's popover.
fn popover(h: &Rig) -> Rect {
    rect_of(h, Role::Dialog, "Brush Preset picker").expect("the picker")
}

#[test]
fn dragging_the_chip_pickers_grips_keeps_it_finite_and_remembers_the_size() {
    let mut h = bar(Tool::Brush);
    open_chip(&mut h);
    let before = popover(&h);
    // Larger by the corner, past the window's bottom right.
    let corner = before.right_bottom() - vec2(1.0, 1.0);
    drag(&mut h, corner, corner + vec2(2000.0, 2000.0));
    let grown = popover(&h);
    assert!(grown.is_finite() && grown.width() > before.width() && grown.height() > before.height(), "{before:?} -> {grown:?}");
    // Smaller by the corner, past the opposite edges.
    let corner = grown.right_bottom() - vec2(1.0, 1.0);
    drag(&mut h, corner, corner - vec2(3000.0, 3000.0));
    let shrunk = popover(&h);
    assert!(shrunk.is_finite() && shrunk.width() < grown.width() && shrunk.height() < grown.height(), "{grown:?} -> {shrunk:?}");
    // Each edge alone, out and back.
    for (edge, out) in [(shrunk.right_center() - vec2(1.0, 0.0), vec2(400.0, 0.0)), (shrunk.center_bottom() - vec2(0.0, 1.0), vec2(0.0, 400.0))] {
        drag(&mut h, edge, edge + out);
        assert!(popover(&h).is_finite(), "{:?}", popover(&h));
    }
    let left = popover(&h);
    // Closed and opened again, it has the size it was left at.
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(!picker_open(&h), "Escape closes the picker");
    open_chip(&mut h);
    let again = popover(&h);
    assert!((again.size() - left.size()).length() < 1.0, "{left:?} reopened as {again:?}");
}
