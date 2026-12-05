//! #17697: Caps Lock leaves the Eraser's Block square as it is; Brush and Pencil mode, the Pencil and the Brush keep
//! the precise crosshair.

use craft::behavior::{Cursor, PaintedCursor};
use craft::ui::runtime::windows::WindowHost;
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// The tool cursor over the canvas with Caps Lock off, then on.
fn cursors(tool: Tool, eraser_mode: &str) -> (Cursor, Cursor) {
    cursors_with(tool, eraser_mode, None)
}

/// [`cursors`] with `painting` as the Painting Cursors preference when given.
fn cursors_with(tool: Tool, eraser_mode: &str, painting: Option<&str>) -> (Cursor, Cursor) {
    let mut h = harness(tool);
    if let Some(value) = painting {
        h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": value})).unwrap();
    }
    h.state_mut().ui.tool_options.eraser_mode = eraser_mode.into();
    // A tip wide enough to draw its outline rather than the small-tip crosshair.
    h.state_mut().session.tools.brush.size = 40.0;
    let at = |h: &mut Harness<'static, Box<PhotocraftApp>>, caps: bool, x: f32| {
        WindowHost::of(&h.ctx).set_caps_lock(Some(caps));
        hover(h, x, 150.0, Modifiers::NONE);
        h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone()).expect("the tool cursor over the canvas")
    };
    // The same pointer position both times, after a move so each state is drawn fresh.
    at(&mut h, false, 90.0);
    let off = at(&mut h, false, 100.0);
    at(&mut h, true, 90.0);
    let on = at(&mut h, true, 100.0);
    (off, on)
}

#[test]
fn caps_lock_keeps_the_block_square() {
    let (off, on) = cursors(Tool::Eraser, "block");
    assert!(matches!(off, Cursor::Painted(_)), "Block mode draws its square: {off:?}");
    assert_ne!(on, Cursor::Painted(PaintedCursor::PreciseCrosshair), "no precise crosshair in Block mode");
    assert_eq!(on, off, "Caps Lock leaves the Block square unchanged");
}

#[test]
fn caps_lock_still_gives_the_crosshair_elsewhere() {
    for (tool, mode) in [(Tool::Eraser, "pencil"), (Tool::Pencil, "brush"), (Tool::Brush, "brush"), (Tool::Eraser, "brush")] {
        let (off, on) = cursors(tool, mode);
        assert_ne!(off, Cursor::Painted(PaintedCursor::PreciseCrosshair), "{tool:?} in {mode} mode: no crosshair with Caps Lock off");
        assert_eq!(on, Cursor::Painted(PaintedCursor::PreciseCrosshair), "{tool:?} in {mode} mode: Caps Lock gives the precise crosshair");
    }
}

/// The Normal Brush Tip swap that Precise gets from Caps Lock (#16830) hides the pointer for a pixel tip as wide as
/// the crosshair, and the app draws no outline for it: the Pencil and the Eraser's Pencil mode keep the crosshair.
#[test]
fn precise_with_caps_lock_keeps_the_crosshair_for_the_pencil() {
    for (tool, mode) in [(Tool::Pencil, "brush"), (Tool::Eraser, "pencil")] {
        let (off, on) = cursors_with(tool, mode, Some("precise"));
        assert_eq!(off, Cursor::Painted(PaintedCursor::PreciseCrosshair), "{tool:?} in {mode} mode: Precise is the crosshair");
        assert_eq!(on, Cursor::Painted(PaintedCursor::PreciseCrosshair), "{tool:?} in {mode} mode: Precise + Caps Lock keeps the crosshair");
    }
}

/// Under Precise + Caps Lock, the Shift line preview draws the brush footprint exactly when the cursor shows no tip:
/// the Pencil (#20729) and the Eraser's Block mode (#20727) keep the crosshair and need it; the round Brush shows
/// the ring and must not get a second footprint over it (#20723).
#[test]
fn precise_caps_lock_line_preview_footprint_only_without_a_tip() {
    for (tool, mode) in [(Tool::Pencil, "brush"), (Tool::Eraser, "pencil"), (Tool::Eraser, "block"), (Tool::Brush, "brush")] {
        let mut h = harness(tool);
        h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": "precise"})).unwrap();
        h.state_mut().ui.tool_options.eraser_mode = mode.into();
        h.state_mut().session.tools.brush.size = 40.0;
        WindowHost::of(&h.ctx).set_caps_lock(Some(true));
        hover(&mut h, 90.0, 150.0, Modifiers::NONE);
        hover(&mut h, 100.0, 150.0, Modifiers::NONE);
        let app = h.state();
        assert!(app.caps_lock, "Caps Lock reaches the app");
        let cursor = app.canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone()).expect("the tool cursor over the canvas");
        let no_tip = cursor == Cursor::Painted(PaintedCursor::PreciseCrosshair);
        let footprint = crate::stroke_constraint::line_preview_footprint(app, tool);
        assert_eq!(footprint, no_tip, "{tool:?} in {mode} mode: footprint shown iff the cursor shows no tip ({cursor:?})");
    }
}
