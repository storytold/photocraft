//! Quick Selection follows the brush-tip crosshair preference, leaving the subtraction badge clear (#25433).

use craft::behavior::{Cursor, CursorBadge, PaintedCursor};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

fn marks(h: &mut Harness<'static, Box<PhotocraftApp>>, mods: Modifiers) -> (bool, Option<CursorBadge>) {
    hover(h, 100.0, 150.0, mods);
    match h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.as_ref()) {
        Some(Cursor::Painted(PaintedCursor::Circle { centre, badge, .. } | PaintedCursor::Outline { centre, badge, .. })) => (*centre, *badge),
        other => panic!("expected a brush ring, got {other:?}"),
    }
}

#[test]
fn quick_selection_shows_the_requested_crosshair_except_while_subtracting() {
    let mut h = harness(Tool::QuickSelection);
    h.state_mut().run("select.rect", json!({"x": 20, "y": 20, "width": 120, "height": 120})).unwrap();
    for tip in ["normalTip", "fullSizeTip"] {
        for show in [true, false] {
            h.state_mut().run("prefs.set", json!({"values": {"cursors.painting": tip, "cursors.showCrosshairInBrushTip": show}})).unwrap();
            assert_eq!(marks(&mut h, Modifiers::NONE), (show, None), "{tip}, crosshair {show}");
            assert_eq!(marks(&mut h, Modifiers::ALT), (false, Some(CursorBadge::Subtract)));
            assert_eq!(marks(&mut h, Modifiers::NONE), (show, None), "releasing Alt restores the ring");
        }
    }
    h.state_mut().run("prefs.set", json!({"values": {"cursors.showCrosshairInBrushTip": true}})).unwrap();
    h.state_mut().run("select.deselect", json!({})).unwrap();
    assert_eq!(marks(&mut h, Modifiers::ALT), (true, None), "with nothing selected Alt changes nothing");
}
