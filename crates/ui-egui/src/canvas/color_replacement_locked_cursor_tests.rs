//! #17761: on a Lock All layer the Color Replacement tool's size and hardness keys and the Alt+right-drag still change
//! the tool. The cursors there are in `color_replacement_pasteboard_cursor_tests` and
//! `color_replacement_pixel_lock_cursor_tests`. Driven through real egui input on the real canvas.

use egui::{Key, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

fn pixel_layer() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(Tool::ColorReplacement);
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    h
}

#[test]
fn size_and_hardness_keys_and_the_resize_drag_work_on_a_locked_layer() {
    let mut h = pixel_layer();
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    hover(&mut h, 100.0, 150.0, Modifiers::NONE);
    let size = h.state().session.tools.brush.size;
    h.key_press(Key::CloseBracket);
    h.run_steps(2);
    let bigger = h.state().session.tools.brush.size;
    assert!(bigger > size, "] grows the tip: {size} -> {bigger}");
    h.state_mut().run("tools.setBrush", json!({"hardness": 0.0})).unwrap();
    h.key_press_modifiers(Modifiers::SHIFT, Key::CloseBracket);
    h.run_steps(2);
    assert!(h.state().session.tools.brush.hardness > 0.0, "Shift+] hardens the tip");

    let from = screen(&h, 100.0, 150.0);
    let alt = Modifiers::ALT;
    h.event(egui::Event::ModifiersChanged(alt));
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: PointerButton::Secondary, pressed: true, modifiers: alt });
    h.run_steps(1);
    for i in 1..=6 {
        h.event(egui::Event::PointerMoved(from + vec2(i as f32 * 8.0, 0.0)));
        h.run_steps(1);
    }
    h.event(egui::Event::PointerButton { pos: from + vec2(48.0, 0.0), button: PointerButton::Secondary, pressed: false, modifiers: alt });
    h.run_steps(2);
    assert_ne!(h.state().session.tools.brush.size, bigger, "Alt+right-drag resizes the tip");
}
