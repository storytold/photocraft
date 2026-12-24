//! #28262: Caps Lock turns the Eyedropper's Standard cursor into the precise target and leaves the Precise one alone.
//! The painting tools' Alt stand-in and the other tools that follow Other Cursors keep swapping with Caps Lock.

use craft::behavior::{Cursor, IconId, PaintedCursor};
use craft::ui::runtime::windows::WindowHost;
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// The tool cursor over the canvas with Other Cursors at `other` and Caps Lock at `caps`.
fn cursor(h: &mut Harness<'static, Box<PhotocraftApp>>, other: &str, caps: bool, mods: Modifiers) -> Cursor {
    h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": other})).unwrap();
    WindowHost::of(&h.ctx).set_caps_lock(Some(caps));
    hover(h, 100.0, 150.0, mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone()).expect("the tool cursor over the canvas")
}

fn is_target(cursor: &Cursor) -> bool {
    matches!(cursor, Cursor::Painted(PaintedCursor::Circle { centre: true, .. }))
}

#[test]
fn caps_lock_leaves_the_precise_eyedropper_alone() {
    let mut h = harness(Tool::Eyedropper);
    for mods in [Modifiers::NONE, Modifiers::SHIFT] {
        let off = cursor(&mut h, "precise", false, mods);
        assert!(is_target(&off), "Precise shows the target with {mods:?}, got {off:?}");
        assert_eq!(cursor(&mut h, "precise", true, mods), off, "Caps Lock keeps it with {mods:?}");
    }
}

#[test]
fn caps_lock_still_switches_the_standard_eyedropper() {
    let mut h = harness(Tool::Eyedropper);
    // Precise with Caps Lock on first: nothing of it may stay behind.
    cursor(&mut h, "precise", true, Modifiers::NONE);
    let off = cursor(&mut h, "standard", false, Modifiers::NONE);
    assert!(matches!(&off, Cursor::Painted(PaintedCursor::Tool { icon, .. }) if *icon == IconId::new("eyedropper")), "got {off:?}");
    let on = cursor(&mut h, "standard", true, Modifiers::NONE);
    assert!(is_target(&on), "Caps Lock gives the target, got {on:?}");
}

#[test]
fn caps_lock_still_inverts_precise_for_the_other_tools() {
    for (tool, mods) in [(Tool::Lasso, Modifiers::NONE), (Tool::Pen, Modifiers::NONE), (Tool::Brush, Modifiers::ALT)] {
        let mut h = harness(tool);
        let standard = cursor(&mut h, "standard", false, mods);
        let precise = cursor(&mut h, "precise", false, mods);
        assert_ne!(precise, standard, "{tool:?}: Precise changes the cursor");
        assert_eq!(cursor(&mut h, "precise", true, mods), standard, "{tool:?}: Caps Lock swaps Precise back");
    }
}
