//! #18119: with nothing selected, the options bar's Add, Subtract and Intersect buttons leave the Marquees' pointer the
//! plain crosshair, also with Shift, Alt or Shift+Alt held over Add or Intersect, as in the reference application.
//! With a selection the buttons badge the pointer inside and outside it, and Shift's "+" and Alt's "−" win over the
//! button. A drag without a selection does what it did before. Driven through real egui input on the real canvas; the
//! assertions read the cursor the tool asked the tool host for.

use craft::behavior::{Cursor, CursorBadge, PaintedCursor};
use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

/// Points away from the harness's guide at x = 200: one outside the selection the tests make, one inside it.
const OUTSIDE: [f32; 2] = [100.0, 150.0];
const INSIDE: [f32; 2] = [320.0, 40.0];

/// The options bar's modes (`ui.selection_mode()`): 1 Add, 2 Subtract, 3 Intersect.
const ADD: u8 = 1;
const SUBTRACT: u8 = 2;
const INTERSECT: u8 = 3;

const SHIFT_ALT: Modifiers = Modifiers { shift: true, alt: true, ..Modifiers::NONE };

fn cursor(h: &mut Harness<'static, Box<PhotocraftApp>>, at: [f32; 2], mods: Modifiers) -> Option<Cursor> {
    hover(h, at[0], at[1], mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

/// The selection-operation badge `cursor` carries, whatever pointer it rides on.
fn badge(cursor: &Option<Cursor>) -> Option<CursorBadge> {
    match cursor {
        Some(Cursor::Painted(PaintedCursor::Badged { badge, .. })) => Some(*badge),
        Some(Cursor::Painted(PaintedCursor::PointerTool { badge, .. } | PaintedCursor::Tool { badge, .. })) => *badge,
        _ => None,
    }
}

#[test]
fn mode_buttons_leave_the_crosshair_plain_while_nothing_is_selected() {
    let mut h = harness(Tool::RectMarquee);
    let plain = cursor(&mut h, OUTSIDE, Modifiers::NONE);
    assert_eq!(badge(&plain), None, "the New button, no badge");
    // Shift+Alt over Subtract was not measured and keeps its badge, so the keys go with another button.
    for (mode, mods) in [(ADD, Modifiers::NONE), (ADD, Modifiers::ALT), (SUBTRACT, Modifiers::NONE), (INTERSECT, SHIFT_ALT)] {
        h.state_mut().ui.set_selection_mode(mode);
        assert_eq!(cursor(&mut h, OUTSIDE, mods), plain, "mode {mode}, {mods:?}, nothing selected: plain");
    }
}

#[test]
fn mode_buttons_badge_the_crosshair_with_a_selection_and_keys_win() {
    let mut h = harness(Tool::RectMarquee);
    h.state_mut().run("select.rect", json!({"x": 300, "y": 20, "width": 50, "height": 50})).unwrap();
    for (mode, at, mods, shown) in [
        (ADD, OUTSIDE, Modifiers::NONE, CursorBadge::Add),
        (ADD, INSIDE, Modifiers::NONE, CursorBadge::Add),
        (INTERSECT, OUTSIDE, Modifiers::ALT, CursorBadge::Subtract),
        (SUBTRACT, OUTSIDE, Modifiers::NONE, CursorBadge::Subtract),
        (SUBTRACT, INSIDE, Modifiers::SHIFT, CursorBadge::Add),
        (INTERSECT, OUTSIDE, Modifiers::NONE, CursorBadge::Intersect),
    ] {
        h.state_mut().ui.set_selection_mode(mode);
        assert_eq!(badge(&cursor(&mut h, at, mods)), Some(shown), "mode {mode} at {at:?} with {mods:?}");
    }
}

#[test]
fn a_drag_over_the_add_button_with_nothing_selected_still_selects() {
    let mut h = harness(Tool::RectMarquee);
    h.state_mut().ui.set_selection_mode(ADD);
    let (from, to) = (screen(&h, 20.0, 20.0), screen(&h, 120.0, 60.0));
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for k in 1..=3 {
        h.event(egui::Event::PointerMoved(from + (to - from) * (k as f32 / 3.0)));
        h.run_steps(1);
    }
    h.event(egui::Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let state = h.state().session.active().unwrap();
    let bounds = state.doc.selection.as_ref().map(|s| s.content_bounds()).expect("the drag selected");
    let (w, h) = (bounds.x1 - bounds.x0, bounds.y1 - bounds.y0);
    assert!(w > h && h > 20, "the dragged rectangle, wider than tall, got {bounds:?}");
}
