//! #13220: Direct Selection shows its own hollow arrow over the canvas instead of a crosshair,
//! Path Selection's solid arrow while Ctrl/Cmd is held, and keeps the crosshair only when
//! Preferences › Cursors › Other Cursors asks for Precise. Driven through real egui input on the
//! real canvas; the assertions read the cursor the tool asked the tool host for.

use craft::behavior::{Cursor, PaintedCursor};
use egui::Modifiers;
use serde_json::json;

use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

const HOLLOW: Option<Cursor> = Some(Cursor::Painted(PaintedCursor::arrow(true)));
const SOLID: Option<Cursor> = Some(Cursor::Painted(PaintedCursor::arrow(false)));
const CROSSHAIR: Option<Cursor> = Some(Cursor::Painted(PaintedCursor::Crosshair));

/// The cursor the selected tool asked for in the last pass, with the pointer over empty canvas
/// (document point 300, 250) and `m` held.
fn cursor(h: &mut egui_kittest::Harness<'static, Box<crate::PhotocraftApp>>, m: Modifiers) -> Option<Cursor> {
    hover(h, 300.0, 250.0, m);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

/// Idle over the canvas the tool shows its own hollow arrow, not the crosshair.
#[test]
fn direct_selection_idles_on_its_own_hollow_arrow() {
    let mut h = harness(Tool::DirectSelection);
    assert_eq!(cursor(&mut h, Modifiers::NONE), HOLLOW);
}

/// Alt changes nothing: the reference keeps its hollow arrow with Alt held.
#[test]
fn alt_keeps_the_hollow_arrow() {
    let mut h = harness(Tool::DirectSelection);
    assert_eq!(cursor(&mut h, Modifiers::ALT), HOLLOW, "Alt keeps the hollow arrow");
}

/// Ctrl/Cmd shows Path Selection's solid arrow.
#[test]
fn command_shows_the_solid_arrow() {
    let mut h = harness(Tool::DirectSelection);
    assert_eq!(cursor(&mut h, Modifiers::COMMAND), SOLID, "Ctrl/Cmd: Path Selection's solid arrow");
}

/// Precise Other Cursors asks for the crosshair, the one case left as it was, with or without ⌘.
#[test]
fn precise_other_cursors_keep_the_crosshair() {
    let mut h = harness(Tool::DirectSelection);
    h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": "precise"})).unwrap();
    assert_eq!(cursor(&mut h, Modifiers::NONE), CROSSHAIR, "Precise: the crosshair");
    assert_eq!(cursor(&mut h, Modifiers::COMMAND), CROSSHAIR, "Precise wins over the modifier");
}

/// The arrow the tool asks for follows Precise and the path modifier only: idle and with Alt the hollow
/// one, with Ctrl/Cmd the solid one, and for Precise no arrow at all, the crosshair, with or without
/// the modifier.
#[test]
fn the_arrow_follows_precise_and_the_path_modifier_only() {
    let mut h = harness(Tool::DirectSelection);
    assert_eq!(cursor(&mut h, Modifiers::NONE), HOLLOW, "idle: the hollow arrow");
    assert_eq!(cursor(&mut h, Modifiers::ALT), HOLLOW, "Alt: the hollow arrow");
    assert_eq!(cursor(&mut h, Modifiers::COMMAND), SOLID, "Ctrl/Cmd: Path Selection's solid arrow");
    h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": "precise"})).unwrap();
    assert_eq!(cursor(&mut h, Modifiers::NONE), CROSSHAIR, "Precise: the crosshair");
    assert_eq!(cursor(&mut h, Modifiers::COMMAND), CROSSHAIR, "Precise wins over the modifier");
}

/// The arrow stands in for the hidden OS pointer, so the tool asks for it on the first frame the pointer
/// is over the canvas and on the first frame back after the pointer left it: no sizing pass, no fade-in.
#[test]
fn the_hollow_arrow_shows_fully_on_its_first_frame_and_on_reentry() {
    let mut h = harness(Tool::DirectSelection);
    let over = crate::guide_cursor_tests::screen(&h, 300.0, 250.0);
    let asked = |h: &egui_kittest::Harness<'static, Box<crate::PhotocraftApp>>| h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone());
    h.event(egui::Event::PointerMoved(egui::pos2(1.0, 1.0)));
    h.run_steps(2);
    assert_ne!(asked(&h), HOLLOW, "pointer off the canvas: no canvas arrow");
    h.event(egui::Event::PointerMoved(over));
    h.run_steps(1);
    assert_eq!(asked(&h), HOLLOW, "back on the canvas: the hollow arrow on the first frame");
}
