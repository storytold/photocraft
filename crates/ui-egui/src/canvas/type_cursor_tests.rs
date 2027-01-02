//! #12060: the Horizontal Type tool's pointer is an I-beam inside a dotted box where a click starts new text, and the
//! plain I-beam over the glyphs of type a click would edit. Driven through real egui input on the real canvas; the
//! assertions read the cursor the tool asked the tool host for.

use craft::behavior::{Cursor, CursorIcon, PaintedCursor, PointerGlyph};
use craft::ui::runtime::windows::WindowHost;
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use super::new_text_rings;
use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

/// Clear of the fixture's guide at x = 200 and of the text [`with_text`] adds.
const EMPTY: (f32, f32) = (100.0, 250.0);
/// On the glyphs of the text [`with_text`] adds.
const ON_TEXT: (f32, f32) = (60.0, 105.0);

fn new_text() -> Option<Cursor> {
    Some(Cursor::Painted(PaintedCursor::strokes(new_text_rings())))
}

fn plain() -> Option<Cursor> {
    Some(Cursor::System(CursorIcon::Text))
}

fn add_text(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    h.state_mut().run("type.create", json!({"text": "ABCDEFGH", "size": 48, "x": 40, "y": 120})).unwrap();
    h.run_steps(2);
}

fn with_text() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(Tool::Type);
    add_text(&mut h);
    h
}

fn cursor_at(h: &mut Harness<'static, Box<PhotocraftApp>>, (x, y): (f32, f32), m: Modifiers) -> Option<Cursor> {
    hover(h, x, y, m);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

/// The new-text cursor where a click starts new text, the plain I-beam over text a click would edit.
#[test]
fn the_cursor_tells_new_text_from_text_a_click_would_edit() {
    let mut h = harness(Tool::Type);
    assert_eq!(cursor_at(&mut h, ON_TEXT, Modifiers::NONE), new_text(), "no text there yet");
    // The hover hit is remembered for a still pointer; a document change must not keep the stale answer.
    add_text(&mut h);
    assert_eq!(cursor_at(&mut h, ON_TEXT, Modifiers::NONE), plain(), "text added under a still pointer");
    assert_eq!(cursor_at(&mut h, EMPTY, Modifiers::NONE), new_text(), "empty canvas beside the text");
    assert_eq!(cursor_at(&mut h, ON_TEXT, Modifiers::NONE), plain(), "back over the text");
    assert_eq!(cursor_at(&mut h, ON_TEXT, Modifiers::SHIFT), new_text(), "a Shift click over text starts new text");

    // The Type tool is not among the tools Precise Other Cursors swaps for the crosshair, before or after #12060.
    WindowHost::of(&h.ctx).set_caps_lock(Some(false));
    h.state_mut().ui.tool = Tool::Eyedropper;
    h.run_steps(1);
    let eyedropper = cursor_at(&mut h, EMPTY, Modifiers::NONE);
    h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": "precise"})).unwrap();
    assert_ne!(cursor_at(&mut h, EMPTY, Modifiers::NONE), eyedropper, "the preference swaps the Eyedropper's cursor");
    h.state_mut().ui.tool = Tool::Type;
    h.run_steps(1);
    assert_eq!(cursor_at(&mut h, EMPTY, Modifiers::NONE), new_text(), "Precise Other Cursors, empty canvas");
    assert_eq!(cursor_at(&mut h, ON_TEXT, Modifiers::NONE), plain(), "Precise Other Cursors, over text");
}

#[test]
fn command_shows_the_move_cursor_until_it_is_released() {
    let move_cursor = Some(Cursor::Painted(PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::Move))));
    let mut h = with_text();
    for tool in [Tool::Type, Tool::VerticalType, Tool::HorizontalTypeMask, Tool::VerticalTypeMask] {
        h.state_mut().ui.tool = tool;
        h.run_steps(1);
        for at in [EMPTY, ON_TEXT] {
            let own = cursor_at(&mut h, at, Modifiers::NONE);
            assert_ne!(own, move_cursor, "{tool:?} at {at:?}: its own cursor");
            assert_eq!(cursor_at(&mut h, at, Modifiers::COMMAND), move_cursor, "{tool:?} at {at:?} with ⌘");
            assert_eq!(cursor_at(&mut h, at, Modifiers::NONE), own, "{tool:?} at {at:?}: ⌘ released");
        }
    }
}

#[test]
fn command_while_editing_text_shows_no_move_tool_cursor() {
    let mut h = with_text();
    let p = screen(&h, ON_TEXT.0, ON_TEXT.1);
    hover(&mut h, ON_TEXT.0, ON_TEXT.1, Modifiers::NONE);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    assert!(h.state().ui.text_edit.is_some(), "the click edits the text");
    let move_cursor = Some(Cursor::Painted(PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::Move))));
    for at in [EMPTY, ON_TEXT] {
        assert_ne!(cursor_at(&mut h, at, Modifiers::COMMAND), move_cursor, "at {at:?}: ⌘ is the type box's");
    }
}

#[test]
fn the_other_type_tools_keep_their_cursors_over_empty_canvas() {
    let mut h = harness(Tool::Type);
    for tool in [Tool::HorizontalTypeMask, Tool::VerticalTypeMask] {
        h.state_mut().ui.tool = Tool::Type;
        h.run_steps(1);
        assert_eq!(cursor_at(&mut h, EMPTY, Modifiers::NONE), new_text(), "the Type tool's, before {tool:?}");
        h.state_mut().ui.tool = tool;
        h.run_steps(1);
        let cursor = cursor_at(&mut h, EMPTY, Modifiers::NONE);
        assert_ne!(cursor, new_text(), "{tool:?}");
        assert!(matches!(cursor, Some(Cursor::System(_))), "{tool:?}: {cursor:?}");
    }
}

#[test]
fn the_new_text_rings_are_an_i_beam_on_its_baseline_inside_a_dotted_box() {
    let rings = new_text_rings();
    let points = || rings.iter().flatten();
    // The stem runs through the hotspot, upright, longer above it than below (the hotspot is the baseline point).
    let stem = rings.iter().find(|r| r.len() == 2 && r[0].x == 0.0 && r[1].x == 0.0).expect("an upright stem on the hotspot");
    let (top, bottom) = (stem[0].y.min(stem[1].y), stem[0].y.max(stem[1].y));
    assert!(top < 0.0 && bottom > 0.0, "the hotspot lies on the stem");
    assert!(-top > bottom, "the hotspot sits low on the stem, at the baseline");
    // The box is around the whole I-beam, made of many short dashes rather than four lines.
    let (min_x, max_x) = points().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.x), b.max(p.x)));
    let (min_y, max_y) = points().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
    assert!(min_y < top && max_y > bottom && min_x < 0.0 && max_x > 0.0, "the box encloses the I-beam");
    let dashes = rings.iter().filter(|r| r.iter().all(|p| p.x == min_x || p.x == max_x || p.y == min_y || p.y == max_y)).count();
    assert!(dashes > 8, "a dotted box, not four lines: {dashes} dashes");
}
