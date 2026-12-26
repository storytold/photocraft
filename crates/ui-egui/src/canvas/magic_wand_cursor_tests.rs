//! #16817: the Magic Wand's cursor is its own toolbar icon with the hotspot at the wand's tip; Shift, Alt and both
//! badge it only when there is a selection; Precise Other Cursors and Caps Lock give the crosshair; the
//! cursor over a selection is in `move_selection_cursor_tests`. Driven through real egui input on the real canvas; the assertions read
//! the cursor the tool asked the tool host for.

use craft::behavior::{Cursor, CursorBadge, PaintedCursor};
use craft::ui::runtime::windows::WindowHost;
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// A point away from the harness's guide at x = 200.
const AT: [f32; 2] = [100.0, 150.0];

fn cursor_with(h: &mut Harness<'static, Box<PhotocraftApp>>, mods: Modifiers) -> Option<Cursor> {
    hover(h, AT[0], AT[1], mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

/// The wand icon's badge, or a panic when the cursor is not the wand icon.
fn wand_badge(cursor: Option<Cursor>) -> Option<CursorBadge> {
    let Some(Cursor::Painted(PaintedCursor::Tool { icon, badge, .. })) = cursor else { panic!("the wand icon, got {cursor:?}") };
    assert_eq!(icon, crate::icons::tool_icon(Tool::MagicWand), "the toolbar's own icon");
    badge
}

#[test]
fn the_wand_icon_is_badged_only_with_a_selection_and_precise_gives_the_crosshair() {
    let mut h = harness(Tool::MagicWand);
    let standard = cursor_with(&mut h, Modifiers::NONE);
    assert_eq!(wand_badge(standard.clone()), None);
    let Some(Cursor::Painted(PaintedCursor::Tool { hotspot, .. })) = standard else { panic!("an icon cursor") };
    // The wand's tip lies in the upper right quarter of the glyph's 24-unit box.
    assert!((12.0..=24.0).contains(&hotspot.x) && (0.0..12.0).contains(&hotspot.y), "the hotspot is at the tip, got {hotspot:?}");
    let both = Modifiers::SHIFT | Modifiers::ALT;
    for mods in [Modifiers::SHIFT, Modifiers::ALT, both] {
        assert_eq!(wand_badge(cursor_with(&mut h, mods)), None, "no selection: {mods:?} changes nothing");
    }

    // A selection away from the pointer, so the press there would sample, not drag the outline.
    h.state_mut().run("select.rect", json!({"x": 300, "y": 20, "width": 50, "height": 50})).unwrap();
    assert_eq!(wand_badge(cursor_with(&mut h, Modifiers::NONE)), None, "no keys: no badge");
    assert_eq!(wand_badge(cursor_with(&mut h, Modifiers::SHIFT)), Some(CursorBadge::Add));
    assert_eq!(wand_badge(cursor_with(&mut h, Modifiers::ALT)), Some(CursorBadge::Subtract));
    assert_eq!(wand_badge(cursor_with(&mut h, both)), Some(CursorBadge::Intersect));

    let crosshair = Some(Cursor::Painted(PaintedCursor::Crosshair));
    h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": "precise"})).unwrap();
    assert_eq!(cursor_with(&mut h, Modifiers::NONE), crosshair, "Precise: the crosshair");
    h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": "standard"})).unwrap();
    assert_ne!(cursor_with(&mut h, Modifiers::NONE), crosshair, "Standard again: the icon");
    WindowHost::of(&h.ctx).set_caps_lock(Some(true));
    assert_eq!(cursor_with(&mut h, Modifiers::NONE), crosshair, "Caps Lock: the crosshair");
}
