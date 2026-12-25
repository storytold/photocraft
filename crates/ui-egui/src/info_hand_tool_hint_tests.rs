//! The Info panel's line for the Hand tool, and the zoom lines while Ctrl or Alt is held (#28541).

use egui::{Event, Modifiers, PointerButton};

use super::info_zoom_tool_hint_tests::{ZOOM_IN, harness, modifiers, move_pointer, shown};
use crate::canvas::testing::to_screen;
use crate::state::Tool;

const HAND: &str = if cfg!(target_os = "macos") {
    "Drag to scroll the image in any direction.  Option and Command give more options"
} else {
    "Drag to scroll the image in any direction.  Alt and Ctrl give more options"
};

#[test]
fn the_hand_hint_follows_the_keys_and_keeps_its_press_state() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    crate::tool_memory::select(h.state_mut(), Tool::Hand);
    let start = to_screen(h.state(), [200.0, 150.0]);
    move_pointer(&mut h, start);
    assert!(shown(&h, HAND));

    let command = Modifiers { command: true, mac_cmd: cfg!(target_os = "macos"), ctrl: cfg!(not(target_os = "macos")), ..Modifiers::default() };
    modifiers(&mut h, command);
    assert!(shown(&h, ZOOM_IN) && !shown(&h, HAND));
    modifiers(&mut h, Modifiers::ALT);
    assert!(shown(&h, "Zoom out") && !shown(&h, ZOOM_IN));
    modifiers(&mut h, Modifiers::NONE);
    assert!(shown(&h, HAND));

    h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let end = start + egui::vec2(28.0, 18.0);
    move_pointer(&mut h, end);
    modifiers(&mut h, Modifiers::ALT);
    assert!(shown(&h, HAND) && !shown(&h, "Zoom out"), "the drag keeps the line of its press");
    h.event(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::ALT });
    h.run_steps(4);
    assert!(shown(&h, "Zoom out"), "the release shows the line for the keys held then");
}
