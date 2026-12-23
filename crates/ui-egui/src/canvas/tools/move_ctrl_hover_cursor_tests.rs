//! #25465: in the Move tool itself, ⌘ (Ctrl) held over the canvas with no drag running shows the solid arrowhead with
//! no four-way cross, the glyph of a drag of a layer Auto-Select picked. Without ⌘ the cross stays; ⌥ keeps its copy
//! cursor; other tools that ⌘ turns into the Move tool keep the cross. The cases the reference application was not
//! measured in (inside a selection, the transform controls, Quick Mask, the pasteboard) keep their cursor. Driven
//! through real egui input on the real canvas; the assertions read the cursor the tool asked the tool host for.

use craft::behavior::{Cursor, CursorIcon, PaintedCursor, PointerGlyph};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// The cursor the tool host was asked for at document point (`x`, `y`) with `mods` held.
fn cursor_at(h: &mut Harness<'static, Box<PhotocraftApp>>, x: f32, y: f32, mods: Modifiers) -> Option<Cursor> {
    hover(h, x, y, mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

fn cross() -> Option<Cursor> {
    Some(Cursor::Painted(PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::Move))))
}

fn solid_arrowhead() -> Option<Cursor> {
    Some(Cursor::Painted(PaintedCursor::arrow(false)))
}

#[test]
fn command_hover_in_the_move_tool_shows_the_solid_arrowhead_without_the_cross() {
    let mut h = harness(Tool::Move);
    assert_eq!(cursor_at(&mut h, 100.0, 150.0, Modifiers::NONE), cross(), "no modifier: the cross");
    let held = cursor_at(&mut h, 100.0, 150.0, Modifiers::COMMAND);
    assert_ne!(held, cross(), "⌘ held: not the cross");
    assert_eq!(held, solid_arrowhead(), "⌘ held: the solid arrowhead");
    assert_eq!(cursor_at(&mut h, 100.0, 150.0, Modifiers::NONE), cross(), "⌘ released: the cross again");
}

#[test]
fn command_hover_keeps_the_arrowhead_with_auto_select_on_or_off() {
    for auto in [true, false] {
        let mut h = harness(Tool::Move);
        h.state_mut().ui.tool_options.move_auto_select = auto;
        assert_eq!(cursor_at(&mut h, 300.0, 100.0, Modifiers::COMMAND), solid_arrowhead(), "Auto-Select {auto}");
    }
}

#[test]
fn alt_and_shift_keep_todays_cursors() {
    let mut h = harness(Tool::Move);
    let alt = cursor_at(&mut h, 100.0, 150.0, Modifiers::ALT);
    assert_eq!(cursor_at(&mut h, 100.0, 150.0, Modifiers::ALT | Modifiers::COMMAND), alt, "⌘⌥: the ⌥ cursor");
    assert_eq!(cursor_at(&mut h, 100.0, 150.0, Modifiers::SHIFT), cross(), "⇧: the cross");
}

#[test]
fn other_tools_with_command_keep_the_cross() {
    for tool in [Tool::Brush, Tool::RectMarquee, Tool::Eyedropper] {
        let mut h = harness(tool);
        assert_eq!(cursor_at(&mut h, 100.0, 150.0, Modifiers::COMMAND), cross(), "{tool:?} with ⌘");
    }
}

#[test]
fn unmeasured_cases_keep_todays_cursor() {
    // The pasteboard.
    let mut h = harness(Tool::Move);
    assert_eq!(cursor_at(&mut h, -40.0, 150.0, Modifiers::COMMAND), cross(), "over the pasteboard");

    // Inside a selection: the plain arrow, ⌘ or not.
    h.state_mut().run("select.rect", json!({"x": 50, "y": 50, "width": 100, "height": 100})).unwrap();
    assert_eq!(cursor_at(&mut h, 100.0, 100.0, Modifiers::COMMAND), Some(Cursor::System(CursorIcon::Default)), "inside a selection");

    // Show Transform Controls on a selected shape.
    let mut h = harness(Tool::Move);
    h.state_mut().run("shape.create", json!({"kind": "rect", "rect": [150, 100, 100, 100], "fill": "#ff0000"})).unwrap();
    h.state_mut().ui.tool_options.move_show_transform = true;
    h.run_steps(2);
    let plain = cursor_at(&mut h, 175.0, 160.0, Modifiers::NONE);
    assert_eq!(cursor_at(&mut h, 175.0, 160.0, Modifiers::COMMAND), plain, "inside the transform controls");

    // Idle Quick Mask without a selection.
    let mut h = harness(Tool::Move);
    h.state_mut().run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    h.run_steps(2);
    let plain = cursor_at(&mut h, 100.0, 150.0, Modifiers::NONE);
    assert_eq!(cursor_at(&mut h, 100.0, 150.0, Modifiers::COMMAND), plain, "Quick Mask");
}
