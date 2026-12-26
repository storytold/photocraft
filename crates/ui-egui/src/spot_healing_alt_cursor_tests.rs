//! #12561: with Painting Cursors = Normal Brush Tip, holding ⌥ with the Spot Healing Brush shows the
//! same fixed sample target as the Healing Brush (#12113), though its ⌥-click only alerts; releasing
//! ⌥ brings the tip outline back. Ctrl+⌥ (the brush resize drag) and the other brushes keep the tip.
//! The other Painting Cursors settings are in `healing_alt_cursor_tests`.

use craft::behavior::Cursor;
use egui::Modifiers;
use egui_kittest::Harness;

use super::sample_target;
use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// A point away from the harness's guide at x = 200.
const AT: [f32; 2] = [100.0, 150.0];

/// The cursor the tool host was asked for at `AT` with `m` held.
fn cursor(h: &mut Harness<'static, Box<PhotocraftApp>>, m: Modifiers) -> Option<Cursor> {
    hover(h, AT[0], AT[1], m);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

#[test]
fn alt_shows_the_healing_brushs_target_and_releasing_brings_the_tip_back() {
    let mut h = harness(Tool::SpotHealing);
    let plain = cursor(&mut h, Modifiers::NONE);
    assert_ne!(plain, Some(sample_target()), "not the target without ⌥");
    assert_eq!(cursor(&mut h, Modifiers::ALT), Some(sample_target()), "⌥ shows the target");
    assert_eq!(cursor(&mut h, Modifiers::NONE), plain, "releasing ⌥ brings the tip back");
}

/// The resize chord's exclusion itself, on every platform: off macOS the keyboard never reports Ctrl+⌥ as the resize
/// chord, so the canvas test above can't reach it there.
#[test]
fn the_resize_chord_keeps_the_tip_for_the_clone_stamp_and_the_spot_healing_brush() {
    use super::source_target;
    use photocraft_engine::prefs::PaintingCursor;
    for tool in [Tool::CloneStamp, Tool::SpotHealing] {
        assert!(source_target(tool, true, false, PaintingCursor::NormalTip, false), "{tool:?}: ⌥ shows the target");
        assert!(!source_target(tool, true, true, PaintingCursor::NormalTip, false), "{tool:?}: Ctrl+⌥ keeps the tip");
    }
    assert!(source_target(Tool::Healing, true, true, PaintingCursor::NormalTip, false), "the Healing Brush keeps its target");
    assert!(!source_target(Tool::PatternStamp, true, false, PaintingCursor::NormalTip, false), "a brush without a source keeps the tip");
}
