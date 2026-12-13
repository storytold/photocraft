//! Keyboard input for the Scale Effects field (#14995).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;

use super::{SCALE_EFFECTS, dialog, scale};

#[test]
fn scale_effects_arrows_step_one_or_ten_with_shift() {
    let mut h = dialog(SCALE_EFFECTS);
    h.get_by_role_and_label(Role::SpinButton, "Scale").click();
    h.run();
    for (key, modifiers, delta) in [
        (Key::ArrowUp, Modifiers::NONE, 1.0),
        (Key::ArrowDown, Modifiers::NONE, -1.0),
        (Key::ArrowUp, Modifiers::SHIFT, 10.0),
        (Key::ArrowDown, Modifiers::SHIFT, -10.0),
    ] {
        let before = scale(&h);
        h.key_press_modifiers(modifiers, key);
        h.run();
        assert_eq!(scale(&h) - before, delta, "{key:?} with {modifiers:?}");
    }
}
