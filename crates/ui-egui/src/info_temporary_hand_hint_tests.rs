//! Space held with the Zoom tool is the temporary Hand tool: the Info panel shows the Hand tool's hint (#17965).

use egui::Modifiers;

use super::info_zoom_tool_hint_tests::{ZOOM_IN, harness, move_pointer, shown, space};
use crate::canvas::testing::to_screen;

const HAND: &str = if cfg!(target_os = "macos") {
    "Drag to scroll the image in any direction.  Option and Command give more options"
} else {
    "Drag to scroll the image in any direction.  Alt and Ctrl give more options"
};

#[test]
fn space_shows_the_hand_hint_and_its_release_the_zoom_hint() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    let inside = to_screen(h.state(), [200.0, 150.0]);
    move_pointer(&mut h, inside);
    assert!(shown(&h, ZOOM_IN));

    space(&mut h, true, Modifiers::NONE);
    assert!(shown(&h, HAND));
    assert!(!shown(&h, ZOOM_IN));
    space(&mut h, false, Modifiers::NONE);
    assert!(shown(&h, ZOOM_IN), "releasing Space brings the Zoom hint back");
    assert!(!shown(&h, HAND));
}
