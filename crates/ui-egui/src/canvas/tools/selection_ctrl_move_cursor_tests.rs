//! ⌘ (Ctrl on Windows) with a selection tool outside the selection, or with none, hands the press to the temporary
//! Move tool, so the pointer is the Move tool's cursor; ⌘+Alt the move-duplicate cursor the selection shows inside
//! (#19882; the Polygonal Lasso #20372). Releasing ⌘ brings the tool's cursor back. The cursors inside the selection are
//! in `marquee_type_layer_ctrl_cursor_tests` and `marquee_ctrl_shift_inside_cursor_tests`, the close cursor of an open
//! polygon in `polygon_lasso_close_cursor_tests`.
//! Driven through real egui input on the real canvas; the assertions read the cursor the tool asked the tool host for.

use craft::behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// The cursor the tool host was asked for at document point (300, 220) with `mods` held: outside the selection the test
/// makes and off the harness's guide at x = 200.
fn cursor(h: &mut Harness<'static, Box<PhotocraftApp>>, mods: Modifiers) -> Option<Cursor> {
    hover(h, 300.0, 220.0, mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

#[test]
fn command_outside_the_selection_or_without_one_shows_the_move_tools_cursor() {
    let mut h = harness(Tool::Move);
    let mover = cursor(&mut h, Modifiers::NONE);
    assert!(mover.is_some(), "the Move tool asks for a cursor");
    let duplicate = Some(Cursor::from(PaintedCursor::badged(CursorIcon::Default, CursorBadge::Copy)));
    for (tool, selected) in [(Tool::Lasso, false), (Tool::PolygonLasso, true), (Tool::MagneticLasso, true), (Tool::RectMarquee, true)] {
        h.state_mut().ui.tool = tool;
        if selected {
            h.state_mut().run("select.rect", json!({"x": 50, "y": 50, "width": 100, "height": 100})).unwrap();
        }
        let own = cursor(&mut h, Modifiers::NONE);
        assert!(own.is_some() && own != mover && own != duplicate, "{tool:?}: without ⌘ the tool's own cursor, got {own:?}");
        assert_eq!(cursor(&mut h, Modifiers::COMMAND), mover, "{tool:?}, ⌘: the Move tool's cursor");
        assert_eq!(cursor(&mut h, Modifiers::COMMAND | Modifiers::SHIFT), mover, "{tool:?}, ⌘+Shift: the same");
        assert_eq!(cursor(&mut h, Modifiers::COMMAND | Modifiers::ALT), duplicate, "{tool:?}, ⌘+Alt: the move-duplicate cursor");
        assert_eq!(cursor(&mut h, Modifiers::NONE), own, "{tool:?}: releasing ⌘ brings the tool's cursor back");
    }
}
