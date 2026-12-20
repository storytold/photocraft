//! #25363: during the Brush tool's Alt + right-drag resize the pointer is the system arrow, not hidden.

use craft::behavior::{Cursor, CursorIcon, PaintedCursor};
use egui::{Modifiers, PointerButton, vec2};

use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

fn canvas_cursor(h: &egui_kittest::Harness<'static, Box<crate::PhotocraftApp>>) -> Cursor {
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone()).expect("active canvas cursor")
}

#[test]
fn the_brush_shows_the_system_arrow_during_the_resize_drag_and_gets_its_tip_back() {
    let mut h = harness(Tool::Brush);
    hover(&mut h, 100.0, 150.0, Modifiers::NONE);
    let tip = canvas_cursor(&h);
    assert!(!matches!(tip, Cursor::System(CursorIcon::Default) | Cursor::Painted(PaintedCursor::Hidden)), "{tip:?}");

    let from = screen(&h, 100.0, 150.0);
    let alt = Modifiers::ALT;
    h.event(egui::Event::ModifiersChanged(alt));
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: PointerButton::Secondary, pressed: true, modifiers: alt });
    h.run_steps(1);
    for i in 1..=4 {
        h.event(egui::Event::PointerMoved(from + vec2(i as f32 * 8.0, 0.0)));
        h.run_steps(1);
    }
    assert!(h.state().brush_resize.active(), "the resize drag runs");
    assert_eq!(canvas_cursor(&h), Cursor::System(CursorIcon::Default));

    h.event(egui::Event::PointerButton { pos: from + vec2(32.0, 0.0), button: PointerButton::Secondary, pressed: false, modifiers: alt });
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    assert!(!h.state().brush_resize.active());
    assert_ne!(canvas_cursor(&h), Cursor::System(CursorIcon::Default));
}
