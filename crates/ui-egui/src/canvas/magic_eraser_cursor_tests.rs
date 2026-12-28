//! #12001: the Magic Eraser's cursor is its own toolbar icon with the hotspot on the eraser's end at the lower left,
//! also with Shift held. Precise Other Cursors and Caps Lock give the crosshair
//! (`colour_tool_channel_target_cursor_tests`). Driven through real egui input on the real canvas; the assertions read
//! the cursor the tool asked the tool host for.

use craft::behavior::{Cursor, PaintedCursor};
use egui::Modifiers;
use egui_kittest::Harness;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// A point away from the harness's guide at x = 200.
const AT: [f32; 2] = [100.0, 150.0];

fn cursor(h: &mut Harness<'static, Box<PhotocraftApp>>, mods: Modifiers) -> Option<Cursor> {
    hover(h, AT[0], AT[1], mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

#[test]
fn the_standard_cursor_is_the_magic_eraser_icon_with_its_tip_at_the_lower_left() {
    let mut h = harness(Tool::MagicEraser);
    let Some(Cursor::Painted(PaintedCursor::Tool { icon, hotspot, badge, .. })) = cursor(&mut h, Modifiers::NONE) else {
        panic!("an icon cursor, not the crosshair");
    };
    assert_eq!(icon, crate::icons::tool_icon(Tool::MagicEraser), "the toolbar's own icon");
    // The eraser end of the glyph, at the lower left of its 24-unit box: pinned by value so a moved constant fails.
    assert_eq!(hotspot, egui::vec2(4.6, 18.4), "the eraser tip");
    assert!(badge.is_none());
    assert_eq!(cursor(&mut h, Modifiers::SHIFT), cursor(&mut h, Modifiers::NONE), "Shift keeps it");
}
