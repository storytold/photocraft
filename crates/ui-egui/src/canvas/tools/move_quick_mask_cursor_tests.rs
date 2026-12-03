//! #19629: only idle Quick Mask without a selection replaces the Move cross with a plain arrow.

use craft::behavior::{Cursor, CursorIcon, PaintedCursor, PointerGlyph};
use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

fn cursor(h: &mut Harness<'static, Box<PhotocraftApp>>, x: f32, mods: Modifiers) -> Option<Cursor> {
    hover(h, x, 100.0, mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone())
}

fn cross() -> Option<Cursor> {
    Some(Cursor::Painted(PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::Move))))
}

fn arrow() -> Option<Cursor> {
    Some(Cursor::System(CursorIcon::Default))
}

fn enter(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    h.state_mut().run("select.editInQuickMaskMode", json!({"on":true})).unwrap();
    h.run_steps(2);
}

#[test]
fn idle_quick_mask_without_a_selection_uses_the_arrow_and_exit_restores_the_cross() {
    let mut h = harness(Tool::Move);
    assert_eq!(cursor(&mut h, 100.0, Modifiers::NONE), cross());
    enter(&mut h);
    let doc = &h.state().session.active().unwrap().doc;
    assert!(doc.quick_mask.is_some() && doc.quick_mask_unselected && doc.selection.is_none());
    assert_eq!(cursor(&mut h, 100.0, Modifiers::NONE), arrow());
    h.state_mut().run("select.editInQuickMaskMode", json!({"on":false})).unwrap();
    assert_eq!(cursor(&mut h, 100.0, Modifiers::NONE), cross());
}

#[test]
fn a_targeted_alpha_channel_keeps_the_move_cross() {
    let mut h = harness(Tool::Move);
    h.state_mut().run("channel.new", json!({"name":"Alpha","fill":"white"})).unwrap();
    h.state_mut().run("channel.target", json!({"channel":{"alpha":0}})).unwrap();
    assert_eq!(cursor(&mut h, 100.0, Modifiers::NONE), cross());
}

#[test]
fn quick_mask_entered_with_a_selection_keeps_the_move_cross() {
    let mut h = harness(Tool::Move);
    h.state_mut().run("select.rect", json!({"x":50,"y":50,"width":100,"height":100})).unwrap();
    enter(&mut h);
    let doc = &h.state().session.active().unwrap().doc;
    assert!(doc.quick_mask.is_some() && !doc.quick_mask_unselected && doc.selection.is_none());
    assert_eq!(cursor(&mut h, 100.0, Modifiers::NONE), cross());
    assert_eq!(cursor(&mut h, 300.0, Modifiers::NONE), cross());
}

#[test]
fn a_selection_created_in_quick_mask_keeps_the_existing_inside_and_outside_cursors() {
    let mut h = harness(Tool::Move);
    enter(&mut h);
    h.state_mut().run("select.rect", json!({"x":50,"y":50,"width":100,"height":100})).unwrap();
    assert!(h.state().session.active().unwrap().doc.selection.is_some());
    assert_eq!(cursor(&mut h, 100.0, Modifiers::NONE), arrow());
    assert_eq!(cursor(&mut h, 300.0, Modifiers::NONE), cross());
}

#[test]
fn quick_mask_alt_and_drag_cursors_keep_their_existing_precedence() {
    let mut h = harness(Tool::Move);
    enter(&mut h);
    assert_eq!(cursor(&mut h, 100.0, Modifiers::ALT), Some(Cursor::System(CursorIcon::Copy)));
    assert_eq!(cursor(&mut h, 100.0, Modifiers::NONE), arrow());
    let from = screen(&h, 100.0, 100.0);
    h.event(egui::Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    let to = screen(&h, 120.0, 100.0);
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(2);
    assert!(h.state().canvas_tools.mover.dragging(), "real Move gesture owns the pointer");
    assert_eq!(h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone()), arrow());
    h.event(egui::Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
}
