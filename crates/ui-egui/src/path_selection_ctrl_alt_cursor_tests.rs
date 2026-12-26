//! #27213: Path Selection with ⌘⌥ (Ctrl+Alt) held shows its light arrow with a small plus. Driven through real egui
//! input on the real canvas; the assertions read the cursor the tool asked the tool host for.

use craft::behavior::{Cursor, CursorBadge, PaintedCursor};
use craft::keymap::Mods;
use craft::ui::runtime::windows::WindowHost;
use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::cursor_policy::path_selection_cursor;
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

const LIGHT: Option<Cursor> = Some(Cursor::Painted(PaintedCursor::arrow(true)));
const SOLID: Option<Cursor> = Some(Cursor::Painted(PaintedCursor::arrow(false)));
const PLUS: Option<Cursor> = Some(Cursor::Painted(PaintedCursor::hollow_arrow_badged(CursorBadge::Add)));
const CROSSHAIR: Option<Cursor> = Some(Cursor::Painted(PaintedCursor::Crosshair));

fn ctrl_alt() -> Modifiers {
    Modifiers::COMMAND | Modifiers::ALT
}

fn tool_cursor(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<Cursor> {
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

fn pointer(h: &mut Harness<'static, Box<PhotocraftApp>>, m: Modifiers) -> Option<Cursor> {
    hover(h, 110.0, 110.0, m);
    tool_cursor(h)
}

#[test]
fn ctrl_alt_adds_the_plus_and_the_other_keys_do_not() {
    let mut h = harness(Tool::PathSelection);
    assert_eq!(pointer(&mut h, ctrl_alt()), PLUS, "Ctrl+Alt with no path in the document");
    assert_eq!(pointer(&mut h, Modifiers::COMMAND), LIGHT, "Ctrl alone");
    assert_eq!(pointer(&mut h, Modifiers::ALT), LIGHT, "Alt alone");
    assert_eq!(pointer(&mut h, ctrl_alt() | Modifiers::SHIFT), LIGHT, "with Shift too it was not measured");
    // Only the Mac has a Control key beside ⌘, so ask the policy itself.
    let mac_control = Mods { cmd: true, ctrl: true, alt: true, shift: false };
    let cursor = path_selection_cursor(h.state(), mac_control, None, false);
    assert_eq!(Some(cursor), LIGHT, "with the Mac's Control too it was not measured");
    assert_eq!(pointer(&mut h, Modifiers::NONE), LIGHT, "the keys let go");
    // The Path Selection a shape tool lends keeps its own solid arrow.
    h.state_mut().ui.tool = Tool::Rectangle;
    h.run_steps(1);
    assert_eq!(pointer(&mut h, ctrl_alt()), SOLID, "Ctrl+Alt with a shape tool");
}

#[test]
fn precise_other_cursors_and_caps_lock_win_over_the_plus() {
    let mut h = harness(Tool::PathSelection);
    h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": "precise"})).unwrap();
    assert_eq!(pointer(&mut h, ctrl_alt()), CROSSHAIR, "Precise");
    h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": "standard"})).unwrap();
    WindowHost::of(&h.ctx).set_caps_lock(Some(true));
    assert_eq!(pointer(&mut h, ctrl_alt()), CROSSHAIR, "Caps Lock");
}

/// The plus stays for the whole drag, and with no path the drag changes nothing.
#[test]
fn a_ctrl_alt_drag_without_a_path_keeps_the_plus_and_adds_no_history() {
    let mut h = harness(Tool::PathSelection);
    let steps = |h: &Harness<'static, Box<PhotocraftApp>>| h.state().session.active().unwrap().history.entries().len();
    let before = steps(&h);
    hover(&mut h, 110.0, 110.0, ctrl_alt());
    let pos = screen(&h, 110.0, 110.0);
    h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: ctrl_alt() });
    h.run_steps(1);
    let end = screen(&h, 170.0, 150.0);
    h.event(egui::Event::PointerMoved(end));
    h.run_steps(2);
    assert!(crate::canvas::testing::in_gesture(h.state()), "still dragging");
    assert_eq!(tool_cursor(&h), PLUS, "mid-drag");
    h.event(egui::Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: ctrl_alt() });
    h.run_steps(2);
    assert_eq!(steps(&h), before, "no history step");
}
