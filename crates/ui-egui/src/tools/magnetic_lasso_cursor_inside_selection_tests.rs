//! The Magnetic Lasso over an existing selection shows the Lasso's cursors there: the move-outline cursor, the
//! scissors with Ctrl and Ctrl+Shift, the move-duplicate cursor with Ctrl+Alt (#19894).

use craft::behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor, PointerGlyph};
use craft::ui::primitives::ToolIcon;
use craft::ui::runtime::{cursor, windows::WindowHost};
use egui::Modifiers;
use egui_kittest::Harness;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// Inside the 100 x 100 selection the harness gets below; clear of its guide at x = 200.
const INSIDE: (f32, f32) = (100.0, 100.0);
const SHIFT_ALT: Modifiers = Modifiers { shift: true, alt: true, ..Modifiers::NONE };
const CTRL_SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::COMMAND };
const CTRL_ALT: Modifiers = Modifiers { alt: true, ..Modifiers::COMMAND };

/// The Magnetic Lasso over a 400 x 300 document with a selection from (50, 50) to (150, 150), Caps Lock as given.
fn selected(caps_lock: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(Tool::MagneticLasso);
    h.state_mut().run("select.rect", json!({"x": 50, "y": 50, "width": 100, "height": 100})).unwrap();
    WindowHost::of(&h.ctx).set_caps_lock(Some(caps_lock));
    h.run_steps(2);
    h
}

fn shown_at(h: &mut Harness<'static, Box<PhotocraftApp>>, at: (f32, f32), m: Modifiers) -> Option<Cursor> {
    hover(h, at.0, at.1, m);
    cursor::current(&h.ctx)
}

/// The magnetic glyph, with or without a badge.
fn magnetic(shown: &Option<Cursor>) -> Option<Option<CursorBadge>> {
    match shown {
        Some(Cursor::Painted(PaintedCursor::PointerTool { icon, badge, .. })) if *icon == ToolIcon::MagneticLasso.icon() => Some(*badge),
        _ => None,
    }
}

/// The move-selection cursor: the arrow with a dashed rectangle.
fn moving() -> Option<Cursor> {
    Some(Cursor::Painted(PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::RectMarquee))))
}

fn badged(badge: CursorBadge) -> Option<Cursor> {
    Some(PaintedCursor::badged(CursorIcon::Default, badge).into())
}

#[test]
fn inside_the_selection_the_magnetic_lasso_shows_the_selection_cursors() {
    let mut h = selected(false);
    for (m, want) in [
        (Modifiers::NONE, moving()),
        (Modifiers::COMMAND, badged(CursorBadge::Scissors)),
        (CTRL_SHIFT, badged(CursorBadge::Scissors)),
        (CTRL_ALT, badged(CursorBadge::Copy)),
    ] {
        assert_eq!(shown_at(&mut h, INSIDE, m), want, "inside with {m:?}");
    }
    // Shift, Alt and Shift+Alt keep the magnetic glyph with the operation's badge, as outside.
    for (m, badge) in [(Modifiers::SHIFT, CursorBadge::Add), (Modifiers::ALT, CursorBadge::Subtract), (SHIFT_ALT, CursorBadge::Intersect)] {
        let shown = shown_at(&mut h, INSIDE, m);
        assert_eq!(magnetic(&shown), Some(Some(badge)), "inside with {m:?}: {shown:?}");
    }
}

#[test]
fn under_caps_lock_the_selection_cursors_win_over_the_width_circle_except_with_shift() {
    let mut h = selected(true);
    assert_eq!(shown_at(&mut h, INSIDE, Modifiers::NONE), moving());
    assert_eq!(shown_at(&mut h, INSIDE, Modifiers::COMMAND), badged(CursorBadge::Scissors));
    let shown = shown_at(&mut h, INSIDE, Modifiers::SHIFT);
    assert!(matches!(shown, Some(Cursor::Painted(PaintedCursor::Circle { .. }))), "Shift inside under Caps Lock: {shown:?}");
}

#[test]
fn with_an_outline_open_the_move_outline_cursor_never_shows() {
    let mut h = selected(false);
    // An outline begun outside the selection, then the pointer back inside it.
    let p = crate::guide_cursor_tests::screen(&h, 300.0, 250.0);
    h.event(egui::Event::PointerMoved(p));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    assert!(h.state().canvas_tools.selection.outline_open());
    let shown = shown_at(&mut h, INSIDE, Modifiers::NONE);
    assert!(magnetic(&shown).is_some(), "inside with an outline open: {shown:?}");
}

/// The selection's bounds and the newest History step.
fn selection_and_step(h: &Harness<'static, Box<PhotocraftApp>>) -> (Option<Rect>, String) {
    let st = h.state().session.active().unwrap();
    let bounds = st.doc.selection.as_ref().map(|s| s.content_bounds()).filter(|b| !b.is_empty());
    (bounds, st.history.entries().last().unwrap().to_string())
}

/// Drags from inside the selection to `to`, where the press was for a click; the selection's bounds and the step it made.
fn stroke(h: &mut Harness<'static, Box<PhotocraftApp>>, to: (f32, f32)) -> (Option<Rect>, String) {
    let steps = h.state().session.active().unwrap().history.entries().len();
    shown_at(h, INSIDE, Modifiers::NONE);
    for (at, pressed) in [(INSIDE, true), (to, false)] {
        let pos = crate::guide_cursor_tests::screen(h, at.0, at.1);
        h.event(egui::Event::PointerMoved(pos));
        h.run_steps(1);
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    assert!(!h.state().canvas_tools.selection.outline_open(), "to {to:?}: no outline");
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps + 1, "to {to:?}: one step");
    selection_and_step(h)
}

/// #33368: with no outline open, a New-mode drag inside the selection moves it and a click there deselects, as the
/// cursor promises; neither starts an outline.
#[test]
fn a_press_inside_the_selection_moves_it_and_a_click_deselects() {
    let mut h = selected(false);
    // Clear of the guide, the canvas edges and its centre, so nothing snaps.
    assert_eq!(stroke(&mut h, (120.0, 130.0)), (Some(Rect::new(70, 80, 170, 180)), "Move Selection".to_owned()));
    assert_eq!(stroke(&mut h, INSIDE), (None, "Deselect".to_owned()));
}

/// The drag snaps as the other lassos' does.
#[test]
fn a_selection_dragged_near_a_guide_snaps_to_it() {
    let mut h = selected(false);
    // The right edge comes to x = 197, three pixels short of the guide.
    assert_eq!(stroke(&mut h, (147.0, 130.0)), (Some(Rect::new(100, 80, 200, 180)), "Move Selection".to_owned()));
}
