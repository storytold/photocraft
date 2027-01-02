//! #28262: Caps Lock turns the Eyedropper's Standard cursor into the precise target (`other_precise_cursor_tests`) and
//! leaves the Precise one alone. The other tools that follow Other Cursors keep swapping with Caps Lock, the painting
//! tools' Alt stand-in too (`brush_alt_precise_cursor_tests`).

use egui::Modifiers;

use super::other_precise_cursor_tests::{canvas, caps_lock, is_icon, is_target, other_cursor, pointer};
use crate::state::Tool;

#[test]
fn caps_lock_leaves_the_precise_eyedropper_alone() {
    let mut app = canvas(Tool::Eyedropper);
    other_cursor(&mut app, "precise");
    for mods in [Modifiers::NONE, Modifiers::SHIFT] {
        caps_lock(&app, false);
        let off = pointer(&mut app, mods);
        assert!(is_target(&off), "Precise shows the target with {mods:?}, got {off:?}");
        caps_lock(&app, true);
        assert_eq!(pointer(&mut app, mods), off, "Caps Lock keeps it with {mods:?}");
    }
    caps_lock(&app, false);
    other_cursor(&mut app, "standard");
    let back = pointer(&mut app, Modifiers::NONE);
    assert!(is_icon(&back, "eyedropper"), "nothing of the target stays behind under Standard, got {back:?}");
}

#[test]
fn caps_lock_still_inverts_precise_for_the_other_tools() {
    let mut app = canvas(Tool::Lasso);
    for tool in [Tool::Lasso, Tool::Pen] {
        app.ui.tool = tool;
        caps_lock(&app, false);
        other_cursor(&mut app, "standard");
        let standard = pointer(&mut app, Modifiers::NONE);
        other_cursor(&mut app, "precise");
        assert_ne!(pointer(&mut app, Modifiers::NONE), standard, "{tool:?}: Precise changes the cursor");
        caps_lock(&app, true);
        assert_eq!(pointer(&mut app, Modifiers::NONE), standard, "{tool:?}: Caps Lock swaps Precise back");
    }
}
