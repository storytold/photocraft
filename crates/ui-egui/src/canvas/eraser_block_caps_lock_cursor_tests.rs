//! #17697: Caps Lock leaves the Eraser's Block square as it is; under Precise the Pencil and the Block keep the
//! crosshair with it. The crosshair it gives the Pencil and the Brush is in `pencil_cursor_cross_tests` and
//! `no_cursor_while_painting_tests`.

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
    let mut h = harness(tool);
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

/// Under Precise + Caps Lock, the Shift line preview draws the brush footprint exactly when the cursor shows no tip:
/// the Pencil (#20729) and the Eraser's Block mode (#20727) keep the crosshair and need it; the round Brush shows
/// the ring and must not get a second footprint over it (#20723).
#[test]
fn precise_caps_lock_line_preview_footprint_only_without_a_tip() {
    let mut h = harness(Tool::Pencil);
    h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": "precise"})).unwrap();
    h.state_mut().ui.tool_options.eraser_mode = "block".into();
    for tool in [Tool::Pencil, Tool::Eraser, Tool::Brush] {
        h.state_mut().ui.tool = tool;
        h.run_steps(1);
        h.state_mut().session.tools.brush.size = 40.0;
        WindowHost::of(&h.ctx).set_caps_lock(Some(true));
        hover(&mut h, 90.0, 150.0, Modifiers::NONE);
        hover(&mut h, 100.0, 150.0, Modifiers::NONE);
        let app = h.state();
        assert!(app.caps_lock, "Caps Lock reaches the app");
        let cursor = app.canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone()).expect("the tool cursor over the canvas");
        let no_tip = cursor == Cursor::Painted(PaintedCursor::PreciseCrosshair);
        let footprint = crate::stroke_constraint::line_preview_footprint(app, tool);
        let ring = matches!(cursor, Cursor::Painted(PaintedCursor::Circle { .. }));
        assert_eq!((no_tip, ring), (tool != Tool::Brush, tool == Tool::Brush), "{tool:?}: only the Brush swaps the crosshair for its ring ({cursor:?})");
        assert_eq!(footprint, no_tip, "{tool:?}: footprint shown iff the cursor shows no tip ({cursor:?})");
    }
}
