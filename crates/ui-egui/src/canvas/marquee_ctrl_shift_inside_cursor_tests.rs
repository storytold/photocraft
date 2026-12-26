//! #18120: with a selection and a Marquee in New mode, Ctrl+Shift over the selection shows the arrow with the scissors,
//! the same as Ctrl, as in the reference application; Ctrl+Alt keeps the copy badge. The Lasso shares the code and
//! the measured cursors (`tool-lasso-modifier-badges` spec §4.3). Driven through real egui input on
//! the real canvas; the assertions read the cursor the tool asked the tool host for.

use craft::behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// Inside the selection the tests make, away from the harness's guide at x = 200.
const INSIDE: [f32; 2] = [100.0, 150.0];

const CTRL_SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::COMMAND };
const CTRL_ALT: Modifiers = Modifiers { alt: true, ..Modifiers::COMMAND };

fn cursor(h: &mut Harness<'static, Box<PhotocraftApp>>, mods: Modifiers) -> Option<Cursor> {
    hover(h, INSIDE[0], INSIDE[1], mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

fn select_around(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    h.state_mut().run("select.rect", json!({"x": 50, "y": 100, "width": 100, "height": 100})).unwrap();
}

fn badged(badge: CursorBadge) -> Option<Cursor> {
    Some(PaintedCursor::badged(CursorIcon::Default, badge).into())
}

#[test]
fn ctrl_shift_inside_the_selection_shows_the_scissors_like_ctrl_and_ctrl_alt_the_copy_badge() {
    let mut h = harness(Tool::RectMarquee);
    select_around(&mut h);
    for tool in [Tool::RectMarquee, Tool::Lasso] {
        h.state_mut().ui.tool = tool;
        assert_eq!(cursor(&mut h, Modifiers::COMMAND), badged(CursorBadge::Scissors), "{tool:?} with Ctrl inside");
        assert_eq!(cursor(&mut h, CTRL_SHIFT), badged(CursorBadge::Scissors), "{tool:?} with Ctrl+Shift inside: the same as Ctrl");
        assert_eq!(cursor(&mut h, CTRL_ALT), badged(CursorBadge::Copy), "{tool:?} with Ctrl+Alt inside");
    }
}
