//! The Magnetic Lasso's Caps Lock cursor through the app's canvas: the width circle carries a centre mark on the
//! hotspot, Width 1 shows four dots instead, and no key puts a badge on either (#19898).

use craft::behavior::{Cursor, PaintedCursor};
use craft::ui::runtime::{cursor, windows::WindowHost};
use egui::Modifiers;

use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// The cursors shown with Caps Lock on and the given Width, over the document with no key and with Shift held.
fn caps_lock_cursors(width: f32) -> [Option<Cursor>; 2] {
    let mut h = harness(Tool::MagneticLasso);
    h.state_mut().ui.tool_options.magnetic.width = width;
    WindowHost::of(&h.ctx).set_caps_lock(Some(true));
    [Modifiers::NONE, Modifiers::SHIFT].map(|mods| {
        // The fixture's vertical guide is at x = 200. Hover clear of it.
        hover(&mut h, 100.0, 100.0, mods);
        cursor::current(&h.ctx)
    })
}

#[test]
fn the_caps_lock_width_circle_marks_its_centre_without_a_badge() {
    for shown in caps_lock_cursors(10.0) {
        assert!(
            matches!(shown, Some(Cursor::Painted(PaintedCursor::Circle { centre: true, badge: None, .. }))),
            "Width 10: a circle with a centre mark and no badge, got {shown:?}"
        );
    }
}

#[test]
fn width_one_shows_four_dots_instead_of_a_circle() {
    for shown in caps_lock_cursors(1.0) {
        assert_eq!(shown, Some(Cursor::Painted(PaintedCursor::FourDots)));
    }
}
