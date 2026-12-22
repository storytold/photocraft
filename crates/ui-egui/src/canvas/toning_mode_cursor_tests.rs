//! #12817: the Dodge, Burn, Sponge and Blur tools show the "no" cursor over the canvas in the
//! documents they refuse (Indexed Color and Bitmap), and their brush cursor in the modes they paint.

use craft::behavior::Cursor;
use egui::{CursorIcon, Modifiers};
use serde_json::json;

use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

#[test]
fn toning_tools_show_not_allowed_only_in_indexed_and_bitmap() {
    for (mode, blocked) in [("rgb", false), ("grayscale", false), ("cmyk", false), ("lab", false), ("indexedColor", true), ("bitmap", true)] {
        let mut h = harness(Tool::Dodge);
        if mode == "bitmap" {
            h.state_mut().run("image.mode.grayscale", json!({})).unwrap();
            h.state_mut().run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
        } else if mode != "rgb" {
            h.state_mut().run(&format!("image.mode.{mode}"), json!({})).unwrap();
        }
        for tool in [Tool::Dodge, Tool::Burn, Tool::Sponge, Tool::Blur] {
            h.state_mut().ui.tool = tool;
            // Alt swaps Dodge with Burn and Blur with Sharpen; the stroke it starts is refused in the same modes.
            for held in [Modifiers::NONE, Modifiers::ALT] {
                let shown = hover(&mut h, 100.0, 150.0, held);
                let cursor = h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.as_ref());
                if blocked {
                    assert_eq!(shown, CursorIcon::NotAllowed, "{tool:?} in {mode}, {held:?}");
                } else {
                    assert!(matches!(cursor, Some(Cursor::Painted(_))), "{tool:?} in {mode}, {held:?}: {cursor:?}");
                }
            }
            assert_ne!(hover(&mut h, 100.0, 150.0, Modifiers::COMMAND), CursorIcon::NotAllowed, "{tool:?} in {mode}: Ctrl is the Move tool");
        }
    }
}
