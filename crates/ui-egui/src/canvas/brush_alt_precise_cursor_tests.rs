//! #28263: with Other Cursors on Precise, a painting tool's Alt eyedropper shows the Eyedropper tool's own target.

use craft::behavior::{Cursor, PaintedCursor};
use egui::Modifiers;
use serde_json::json;

use super::other_precise_cursor_tests::{canvas, caps_lock, is_icon, is_target, other_cursor, pointer};
use crate::PhotocraftApp;
use crate::state::Tool;

/// The Brush's Alt cursor with these preferences and Caps Lock.
fn alt_cursor(app: &mut PhotocraftApp, painting: &str, other: &str, caps: bool) -> Cursor {
    app.run("prefs.set", json!({"path": "cursors.painting", "value": painting})).unwrap();
    other_cursor(app, other);
    caps_lock(app, caps);
    pointer(app, Modifiers::ALT)
}

/// Precise Painting Cursors change the brush tip only, and Caps Lock (not measured) keeps swapping the cursor.
#[test]
fn only_precise_other_cursors_give_the_alt_eyedropper_the_target() {
    let mut app = canvas(Tool::Brush);
    let precise = alt_cursor(&mut app, "normalTip", "precise", false);
    assert!(is_target(&precise), "got {precise:?}");
    app.ui.tool = Tool::PaintBucket;
    assert_eq!(pointer(&mut app, Modifiers::ALT), precise, "the Paint Bucket, which has a cursor of its own");
    app.ui.tool = Tool::Eyedropper;
    assert_eq!(pointer(&mut app, Modifiers::NONE), precise, "the Eyedropper tool's own target");

    app.ui.tool = Tool::Brush;
    for painting in ["normalTip", "precise"] {
        let standard = alt_cursor(&mut app, painting, "standard", false);
        assert!(is_icon(&standard, "eyedropper"), "Standard, painting {painting}: got {standard:?}");
    }
    assert_eq!(alt_cursor(&mut app, "normalTip", "standard", true), Cursor::Painted(PaintedCursor::Crosshair), "Standard with Caps Lock");
    let swapped = alt_cursor(&mut app, "normalTip", "precise", true);
    assert!(is_icon(&swapped, "eyedropper"), "Precise with Caps Lock: got {swapped:?}");
}
