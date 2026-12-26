//! #16822, #28278: Quick Selection's ring shows what a stroke will do. With a selection ⇧ puts a "+"
//! at its centre and ⌥ or ⇧⌥ a "−"; otherwise the options bar's mode decides. Over the selection a
//! New press would drag, the pointer is the marquees' move-selection cursor. Driven through real egui input on the real canvas; the
//! assertions read the cursor the tool asked the tool host for.

use craft::behavior::{Cursor, CursorBadge, PaintedCursor};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::{QuickSelectionMode, Tool};

/// A point away from the harness's guide at x = 200, outside the selection of [`quick_selection`].
const AT: [f32; 2] = [100.0, 150.0];
/// A point inside that selection.
const INSIDE: [f32; 2] = [60.0, 60.0];

/// The cursor the tool host was asked for at `AT` with `m` held.
fn cursor(h: &mut Harness<'static, Box<PhotocraftApp>>, m: Modifiers) -> Option<Cursor> {
    cursor_at(h, AT, m)
}

/// The cursor the tool host was asked for at `at` with `m` held.
fn cursor_at(h: &mut Harness<'static, Box<PhotocraftApp>>, at: [f32; 2], m: Modifiers) -> Option<Cursor> {
    hover(h, at[0], at[1], m);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

/// The ring's badge, `Some(None)` for a ring without one; `None` for any other cursor.
fn ring_badge(c: &Option<Cursor>) -> Option<Option<CursorBadge>> {
    match c {
        Some(Cursor::Painted(PaintedCursor::Circle { badge, .. } | PaintedCursor::Outline { badge, .. })) => Some(*badge),
        _ => None,
    }
}

/// The ring without its centre mark and badge: the tip's shape alone.
fn ring(c: &Option<Cursor>) -> Option<PaintedCursor> {
    match c {
        Some(Cursor::Painted(p @ (PaintedCursor::Circle { .. } | PaintedCursor::Outline { .. }))) => Some(p.clone().marked(false, None)),
        _ => None,
    }
}

/// Quick Selection with a 100 px tip, over a document with a selection when `selected`.
fn quick_selection(selected: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(Tool::QuickSelection);
    h.state_mut().session.tools.brush.size = 100.0;
    if selected {
        h.state_mut().run("select.rect", json!({"x": 20, "y": 20, "width": 120, "height": 120})).unwrap();
    }
    h
}

#[test]
fn alt_over_a_selection_marks_the_centre_of_the_ring() {
    let mut h = quick_selection(true);
    let plain = cursor(&mut h, Modifiers::NONE);
    assert_eq!(ring_badge(&plain), Some(None), "no key: the plain ring");
    let alt = cursor(&mut h, Modifiers::ALT);
    assert_eq!(ring_badge(&alt), Some(Some(CursorBadge::Subtract)), "⌥: the ring with a − at its centre");
    assert_eq!(ring(&alt), ring(&plain), "the ring itself is unchanged");
    assert_eq!(ring_badge(&cursor(&mut h, Modifiers::NONE)), Some(None), "⌥ released: the plain ring again");
}

/// The measured table: (mode, sign with no key); with a selection ⇧ always shows "+" and ⌥ and ⇧⌥ "−", and with
/// nothing selected the keys change nothing.
#[test]
fn the_sign_follows_the_mode_and_the_keys() {
    use CursorBadge::{Add, Subtract};
    let both = Modifiers::SHIFT | Modifiers::ALT;
    for selected in [true, false] {
        let mut h = quick_selection(selected);
        for (mode, sign) in [(QuickSelectionMode::New, None), (QuickSelectionMode::Add, Some(Add)), (QuickSelectionMode::Subtract, Some(Subtract))] {
            h.state_mut().ui.tool_options.quick_selection_mode = mode;
            for (m, with_selection) in [(Modifiers::NONE, sign), (Modifiers::SHIFT, Some(Add)), (Modifiers::ALT, Some(Subtract)), (both, Some(Subtract))] {
                let want = if selected { with_selection } else { sign };
                assert_eq!(ring_badge(&cursor(&mut h, m)), Some(want), "{mode:?}, {m:?}, selection {selected}");
            }
        }
    }
}

/// Over the selection, New with no key drags the outline and shows the marquee's cursor for it; every key and the
/// other modes paint there, so the ring stays.
#[test]
fn new_over_the_selection_shows_the_marquees_move_cursor() {
    let mut h = quick_selection(true);
    h.state_mut().ui.tool = Tool::RectMarquee;
    let marquee = cursor_at(&mut h, INSIDE, Modifiers::NONE);
    h.state_mut().ui.tool = Tool::QuickSelection;
    let over = cursor_at(&mut h, INSIDE, Modifiers::NONE);
    assert!(ring_badge(&over).is_none() && over.is_some(), "no ring: {over:?}");
    assert_eq!(over, marquee, "the marquee's cursor");
    assert_eq!(ring_badge(&cursor_at(&mut h, INSIDE, Modifiers::SHIFT)), Some(Some(CursorBadge::Add)), "⇧ adds there");
    assert_eq!(ring_badge(&cursor_at(&mut h, INSIDE, Modifiers::ALT)), Some(Some(CursorBadge::Subtract)), "⌥ subtracts there");
    for mode in [QuickSelectionMode::Add, QuickSelectionMode::Subtract] {
        h.state_mut().ui.tool_options.quick_selection_mode = mode;
        assert!(matches!(ring_badge(&cursor_at(&mut h, INSIDE, Modifiers::NONE)), Some(Some(_))), "{mode:?} paints there");
    }
}

/// During a drag the pointer shows what the release does: a stroke keeps the sign of its press when the keys change
/// and crosses the selection as a ring; an outline drag keeps its move cursor, and adds once it leaves the selection.
#[test]
fn a_drag_shows_what_its_release_does() {
    let mut h = quick_selection(true);
    let over = cursor_at(&mut h, INSIDE, Modifiers::NONE);
    let none = Modifiers::NONE;
    // Pressed at with these keys, dragged to with those: the ring's sign, or `None` for the move cursor.
    let rows = [
        (AT, none, INSIDE, none, Some(None)),
        (AT, Modifiers::SHIFT, INSIDE, none, Some(Some(CursorBadge::Add))),
        (AT, none, INSIDE, Modifiers::ALT, Some(None)),
        (INSIDE, none, [80.0, 70.0], none, None),
        (INSIDE, none, AT, none, Some(Some(CursorBadge::Add))),
    ];
    for (from, pressed_with, to, dragged_with, sign) in rows {
        hover(&mut h, from[0], from[1], pressed_with);
        let button = |pos, pressed, modifiers| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
        let pos = screen(&h, from[0], from[1]);
        h.event(button(pos, true, pressed_with));
        h.run_steps(1);
        let held = cursor_at(&mut h, to, dragged_with);
        assert_eq!(ring_badge(&held), sign, "{from:?} {pressed_with:?} to {to:?} {dragged_with:?}: {held:?}");
        assert_eq!(held == over, sign.is_none(), "{from:?} to {to:?}: {held:?}");
        // Escape drops the gesture, so the selection stays for the next row.
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        let pos = screen(&h, to[0], to[1]);
        h.event(button(pos, false, none));
        h.run_steps(2);
    }
}

/// The Standard and Precise painting cursors are no ring and were not measured: ⌥ leaves them as
/// they were.
#[test]
fn cursors_without_a_ring_keep_their_pointer() {
    let mut h = quick_selection(true);
    for value in ["standard", "precise"] {
        h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": value})).unwrap();
        let plain = cursor(&mut h, Modifiers::NONE);
        assert_eq!(ring_badge(&plain), None, "{value}: no ring");
        assert_eq!(cursor(&mut h, Modifiers::ALT), plain, "{value}: ⌥ changes nothing");
    }
}
