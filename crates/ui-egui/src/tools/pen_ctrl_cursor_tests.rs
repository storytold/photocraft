//! #27211: with the pen tools, Ctrl (Command on the Mac) is the temporary Direct Selection tool, and off the paths the
//! pointer shows it: the hollow arrow, back to the pen when the key is let go. A path being drawn keeps the default
//! arrow, and Caps Lock and Precise cursors the crosshair. The Freeform Pen without a path: `freeform_pen_ctrl_tests`.

use craft::behavior::{Cursor, PaintedCursor};
use craft::ui::runtime::windows::WindowHost;
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const HOLLOW: Option<Cursor> = Some(Cursor::Painted(PaintedCursor::arrow(true)));
const CROSSHAIR: Option<Cursor> = Some(Cursor::Painted(PaintedCursor::Crosshair));
const EMPTY: [f32; 2] = [100.0, 220.0];

fn pen(tool: Tool) -> H {
    let h = harness(tool);
    WindowHost::of(&h.ctx).set_caps_lock(Some(false));
    h
}

/// The cursor on screen at `at` with `mods` held.
fn cursor(h: &mut H, at: [f32; 2], mods: Modifiers) -> Option<Cursor> {
    hover(h, at[0], at[1], mods);
    craft::ui::runtime::cursor::current(&h.ctx)
}

fn is_pen(cursor: &Option<Cursor>) -> bool {
    matches!(cursor, Some(Cursor::Painted(PaintedCursor::Tool { .. })))
}

fn button(h: &mut H, at: [f32; 2], pressed: bool, modifiers: Modifiers) {
    let pos = screen(h, at[0], at[1]);
    h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers });
    h.run_steps(2);
}

#[test]
fn ctrl_without_a_path_shows_the_hollow_arrow_until_it_is_released() {
    for tool in [Tool::Pen, Tool::CurvaturePen] {
        let mut h = pen(tool);
        let nib = cursor(&mut h, EMPTY, Modifiers::NONE);
        assert!(is_pen(&nib), "{tool:?}: {nib:?}");
        assert_eq!(cursor(&mut h, EMPTY, Modifiers::COMMAND), HOLLOW, "{tool:?}: hovering");

        let steps = h.state().session.active().unwrap().history.entries().len();
        button(&mut h, EMPTY, true, Modifiers::COMMAND);
        let to = [160.0, 180.0];
        assert_eq!(cursor(&mut h, to, Modifiers::COMMAND), HOLLOW, "{tool:?}: dragging");
        button(&mut h, to, false, Modifiers::COMMAND);
        assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "{tool:?}: no history step");
        assert_eq!(cursor(&mut h, to, Modifiers::NONE), nib, "{tool:?}: released");
    }
}

#[test]
fn ctrl_keeps_the_crosshair_of_caps_lock_and_precise_cursors() {
    let mut h = pen(Tool::Pen);
    WindowHost::of(&h.ctx).set_caps_lock(Some(true));
    assert_eq!(cursor(&mut h, EMPTY, Modifiers::COMMAND), CROSSHAIR, "Caps Lock");
    WindowHost::of(&h.ctx).set_caps_lock(Some(false));
    h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": "precise"})).unwrap();
    assert_eq!(cursor(&mut h, EMPTY, Modifiers::COMMAND), CROSSHAIR, "Precise cursors");
}

/// With a path shown the overlay covers the canvas and picks the cursor: the arrow off the path, hovering and dragging,
/// and over an anchor or a segment the same as before.
#[test]
fn ctrl_with_a_shown_path_shows_the_hollow_arrow_off_it_only() {
    for tool in [Tool::Pen, Tool::CurvaturePen, Tool::FreeformPen] {
        let mut h = pen(tool);
        let knots = json!([[60, 60], [160, 60], {"anchor": [260, 60], "in": [230, 20], "out": [290, 100]}, [340, 160]]);
        h.state_mut().run("path.set", json!({"name": "Cursor path", "path": {"subpaths": [{"closed": false, "knots": knots}]}})).unwrap();
        h.state_mut().ui.selected_path = Some("Cursor path".into());
        h.run_steps(3);
        let nib = cursor(&mut h, EMPTY, Modifiers::NONE);
        assert!(is_pen(&nib), "{tool:?}: without Ctrl, {nib:?}");
        for part in [[160.0, 60.0], [60.0, 60.0], [110.0, 60.0]] {
            assert_eq!(cursor(&mut h, part, Modifiers::COMMAND), None, "{tool:?}, {part:?}: the default arrow");
        }
        assert_eq!(cursor(&mut h, EMPTY, Modifiers::COMMAND), HOLLOW, "{tool:?}: off the path");
        button(&mut h, EMPTY, true, Modifiers::COMMAND);
        let to = [160.0, 180.0];
        assert_eq!(cursor(&mut h, to, Modifiers::COMMAND), HOLLOW, "{tool:?}: dragging");
        button(&mut h, to, false, Modifiers::COMMAND);
        assert_eq!(cursor(&mut h, to, Modifiers::NONE), nib, "{tool:?}: released");
    }
}

/// A Type Path takes no copies, as a path being drawn does, but it is no draft.
#[test]
fn ctrl_with_a_shown_type_path_shows_the_hollow_arrow_off_it() {
    let mut h = pen(Tool::Pen);
    let line = json!({"subpaths": [{"closed": false, "knots": [[100, 20], [100, 180]]}]});
    h.state_mut().run("path.set", json!({"name": "work", "path": line})).unwrap();
    h.state_mut().run("type.create", json!({"x": 20, "y": 70, "text": "On a path", "size": 24})).unwrap();
    h.state_mut().run("type.attachToPath", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(cursor(&mut h, [100.0, 180.0], Modifiers::COMMAND), None, "over its anchor: the default arrow");
    assert_eq!(cursor(&mut h, [250.0, 200.0], Modifiers::COMMAND), HOLLOW, "off the path");
}

/// A trace of straight segments stays open when another tool is picked with ⌥ still held, and the Pen draws none of it.
#[test]
fn ctrl_after_leaving_an_open_freeform_trace_shows_the_hollow_arrow() {
    let mut h = pen(Tool::FreeformPen);
    cursor(&mut h, [60.0, 60.0], Modifiers::ALT);
    button(&mut h, [60.0, 60.0], true, Modifiers::ALT);
    button(&mut h, [60.0, 60.0], false, Modifiers::ALT);
    assert!(h.state().canvas_tools.vector.freeform.draft.is_open(), "the trace is open");
    crate::tool_memory::select(h.state_mut(), Tool::Pen);
    let line = json!({"subpaths": [{"closed": false, "knots": [[60, 60], [160, 60]]}]});
    h.state_mut().run("path.set", json!({"name": "work", "path": line})).unwrap();
    h.state_mut().ui.selected_path = Some("work".into());
    h.run_steps(3);
    assert_eq!(cursor(&mut h, EMPTY, Modifiers::COMMAND), HOLLOW);
}

/// Not measured, so as before: Ctrl while a path is being drawn.
#[test]
fn ctrl_on_a_path_being_drawn_shows_no_hollow_arrow() {
    let mut h = pen(Tool::Pen);
    cursor(&mut h, [60.0, 60.0], Modifiers::NONE);
    button(&mut h, [60.0, 60.0], true, Modifiers::NONE);
    button(&mut h, [60.0, 60.0], false, Modifiers::NONE);
    assert!(h.state().ui.pen.is_some(), "a path is being drawn");
    assert_eq!(cursor(&mut h, EMPTY, Modifiers::COMMAND), None, "the default arrow");
}
