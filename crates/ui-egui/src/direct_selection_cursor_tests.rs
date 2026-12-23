//! #13220: Direct Selection's pointer over the canvas is its own hollow arrow, not the crosshair:
//! Path Selection's solid arrow while Ctrl/Cmd is held, and the crosshair only when Preferences ›
//! Cursors › Other Cursors asks for Precise. Driven through real egui input on the real canvas; the
//! assertions read the cursor the tool asked the tool host for.

use craft::behavior::{Cursor, PaintedCursor};
use craft::keymap::Mods;
use craft::ui::runtime::windows::WindowHost;
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

const HOLLOW: Option<Cursor> = Some(Cursor::Painted(PaintedCursor::arrow(true)));
const SOLID: Option<Cursor> = Some(Cursor::Painted(PaintedCursor::arrow(false)));
const CROSSHAIR: Option<Cursor> = Some(Cursor::Painted(PaintedCursor::Crosshair));

/// The cursor the selected tool asked for in the last pass.
fn tool_cursor(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<Cursor> {
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

/// The tool's cursor over empty canvas with `m` held.
fn pointer(h: &mut Harness<'static, Box<PhotocraftApp>>, m: Modifiers) -> Option<Cursor> {
    hover(h, 100.0, 100.0, m);
    tool_cursor(h)
}

/// Idle over the canvas the tool shows its own hollow arrow, not the crosshair.
#[test]
fn direct_selection_idles_on_its_own_hollow_arrow() {
    let mut h = harness(Tool::DirectSelection);
    assert_eq!(pointer(&mut h, Modifiers::NONE), HOLLOW);
}

/// Alt changes nothing: the reference keeps its hollow arrow with Alt held over a segment and over empty canvas. Shift
/// was not measured either, so it keeps the hollow arrow.
#[test]
fn alt_keeps_the_hollow_arrow() {
    let mut h = harness(Tool::DirectSelection);
    assert_eq!(pointer(&mut h, Modifiers::ALT), HOLLOW, "Alt keeps the hollow arrow");
    assert_eq!(pointer(&mut h, Modifiers::SHIFT), HOLLOW, "Shift keeps the hollow arrow");
}

/// Ctrl/Cmd is Path Selection's solid arrow.
#[test]
fn ctrl_or_cmd_is_the_solid_arrow() {
    let mut h = harness(Tool::DirectSelection);
    assert_eq!(pointer(&mut h, Modifiers::COMMAND), SOLID, "Ctrl/Cmd: Path Selection's solid arrow");
    assert_eq!(pointer(&mut h, Modifiers::NONE), HOLLOW, "released: the hollow arrow again");
}

/// Precise Other Cursors asks for the crosshair, the one case the brief leaves as it was, whatever modifier is held.
#[test]
fn precise_other_cursors_keep_the_crosshair() {
    let mut h = harness(Tool::DirectSelection);
    h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": "precise"})).unwrap();
    assert_eq!(pointer(&mut h, Modifiers::NONE), CROSSHAIR, "Precise: the crosshair");
    assert_eq!(pointer(&mut h, Modifiers::COMMAND), CROSSHAIR, "Precise wins over the modifier");
}

/// Caps Lock asks for the crosshair too.
#[test]
fn caps_lock_keeps_the_crosshair() {
    let mut h = harness(Tool::DirectSelection);
    WindowHost::of(&h.ctx).set_caps_lock(Some(true));
    assert_eq!(pointer(&mut h, Modifiers::NONE), CROSSHAIR, "Caps Lock: the crosshair");
}

/// The arrow the tool asks for, without a pointer: idle and with Alt or Shift the hollow one, with Ctrl/Cmd the solid
/// one the reference shows over a segment, and the crosshair for Precise.
#[test]
fn the_arrow_follows_precise_and_the_path_modifier_only() {
    use crate::canvas::cursor_policy::direct_selection_cursor;
    let cmd = Mods { cmd: true, ..Mods::NONE };
    let hollow = |m| direct_selection_cursor(m, false);
    assert_eq!(hollow(Mods::NONE), HOLLOW.unwrap(), "idle: the hollow arrow");
    assert_eq!(hollow(Mods { alt: true, ..Mods::NONE }), HOLLOW.unwrap(), "Alt: the hollow arrow");
    assert_eq!(hollow(Mods { shift: true, ..Mods::NONE }), HOLLOW.unwrap(), "Shift: the hollow arrow");
    assert_eq!(hollow(cmd), SOLID.unwrap(), "Ctrl/Cmd: Path Selection's solid arrow");
    assert_eq!(direct_selection_cursor(Mods::NONE, true), CROSSHAIR.unwrap(), "Precise: the crosshair");
    assert_eq!(direct_selection_cursor(cmd, true), CROSSHAIR.unwrap(), "Precise wins over the modifier");
}

/// The arrow stands in for the OS pointer, so it has to be the tool's cursor on the first frame the pointer is over the
/// canvas and on the first frame back after the pointer left it: no sizing pass or fade-in on the tool's side.
#[test]
fn the_hollow_arrow_shows_fully_on_its_first_frame_and_on_reentry() {
    let mut h = harness(Tool::DirectSelection);
    let at = crate::guide_cursor_tests::screen(&h, 100.0, 100.0);
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    assert_eq!(tool_cursor(&h), HOLLOW, "first frame over the canvas");
    h.event(egui::Event::PointerGone);
    h.run_steps(2);
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    assert_eq!(tool_cursor(&h), HOLLOW, "first frame back on the canvas");
}
