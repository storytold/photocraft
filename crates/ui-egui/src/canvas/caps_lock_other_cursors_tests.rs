//! #16821: Caps Lock gives the Lasso, Crop and Pen tools the precise crosshair; the Eyedropper's target and the tools
//! that keep their cursor are in `other_precise_cursor_tests`. Driven through real egui input on the real canvas; the
//! assertions read the cursor the window was given.

use craft::behavior::{Cursor, CursorIcon, PaintedCursor};
use craft::ui::runtime::windows::WindowHost;
use egui::Modifiers;
use egui_kittest::Harness;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// A point away from the harness's guide at x = 200.
const AT: [f32; 2] = [100.0, 150.0];

fn cursor(h: &mut Harness<'static, Box<PhotocraftApp>>, caps: bool) -> Option<Cursor> {
    WindowHost::of(&h.ctx).set_caps_lock(Some(caps));
    hover(h, AT[0], AT[1], Modifiers::NONE);
    craft::ui::runtime::cursor::current(&h.ctx)
}

/// The precise crosshair, its hotspot at the centre: the system's or the painted one.
fn is_crosshair(cursor: &Option<Cursor>) -> bool {
    matches!(cursor, Some(Cursor::System(CursorIcon::Crosshair) | Cursor::Painted(PaintedCursor::Crosshair)))
}

#[test]
fn caps_lock_gives_the_lasso_crop_and_pen_the_crosshair() {
    let mut h = harness(Tool::Lasso);
    for tool in [Tool::Lasso, Tool::Pen, Tool::Crop] {
        h.state_mut().ui.tool = tool;
        let standard = cursor(&mut h, false);
        assert!(!is_crosshair(&standard), "{tool:?}: without Caps Lock its own cursor, got {standard:?}");
        let caps = cursor(&mut h, true);
        assert!(is_crosshair(&caps), "{tool:?}: Caps Lock gives the crosshair, got {caps:?}");
    }
}
