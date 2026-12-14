//! #19861: Enter and Escape in the Layers panel's Opacity or Fill field end the edit and give the keys back, as in the
//! reference application: Enter commits, Escape puts back the value, and either way the field lets go of the focus,
//! so the next Q toggles Quick Mask with no click elsewhere. Tab still moves to the other field and keeps single-key
//! shortcuts away. The real window, the real keys.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;

use crate::layers_panel_nodes::{H, opacity_fill_harness};

const FIELDS: [&str; 2] = ["Opacity", "Fill"];

/// The focused one of the two fields.
fn focused_field(h: &H) -> Option<&'static str> {
    FIELDS.into_iter().find(|name| h.get_by_role_and_label(Role::SpinButton, name).is_focused())
}

/// The active layer's opacity (`fill` false) or fill.
fn value(h: &H, fill: bool) -> f32 {
    let st = h.state().session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    if fill { layer.fill_opacity } else { layer.opacity }
}

fn quick_mask_on(h: &H) -> bool {
    h.state().session.active().unwrap().doc.quick_mask.is_some()
}

fn press(h: &mut H, key: Key, mods: Modifiers) {
    h.key_press_modifiers(mods, key);
    h.run_steps(4);
}

/// Q as the keyboard sends it: the key and its text.
fn press_q(h: &mut H) {
    h.event(egui::Event::Key { key: Key::Q, physical_key: Some(Key::Q), pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.event(egui::Event::Text("q".into()));
    h.event(egui::Event::Key { key: Key::Q, physical_key: Some(Key::Q), pressed: false, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
}

/// Clicks the field named `name` and types `text` over its whole value.
fn type_into(h: &mut H, name: &str, text: &str) {
    let at = h.get_by_role_and_label(Role::SpinButton, name).rect().center();
    crate::layers_panel_nodes::click(h, at, Modifiers::NONE);
    assert_eq!(focused_field(h), Some(FIELDS.into_iter().find(|f| *f == name).unwrap()), "the click focuses {name}");
    press(h, Key::A, Modifiers::COMMAND);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(3);
}

#[test]
fn enter_commits_and_leaves_the_field_so_q_toggles_quick_mask() {
    for (name, fill) in [("Opacity", false), ("Fill", true)] {
        let mut h = opacity_fill_harness();
        let before = value(&h, fill);
        type_into(&mut h, name, "40");
        press(&mut h, Key::Enter, Modifiers::NONE);
        assert!(value(&h, fill) < before, "{name}: Enter commits the typed value ({} -> {})", before, value(&h, fill));
        assert_eq!(focused_field(&h), None, "{name}: Enter leaves the field");
        assert!(!quick_mask_on(&h));
        press_q(&mut h);
        assert!(quick_mask_on(&h), "{name}: the next Q toggles Quick Mask");
    }
}

#[test]
fn escape_puts_back_the_value_and_leaves_the_field_so_q_toggles_quick_mask() {
    for (name, fill) in [("Opacity", false), ("Fill", true)] {
        let mut h = opacity_fill_harness();
        let before = value(&h, fill);
        let steps = h.state().session.active().unwrap().history.past_len();
        type_into(&mut h, name, "40");
        press(&mut h, Key::Escape, Modifiers::NONE);
        assert_eq!(value(&h, fill), before, "{name}: Escape keeps the value from before the typing");
        assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "{name}: Escape adds no history state");
        assert_eq!(focused_field(&h), None, "{name}: Escape leaves the field");
        press_q(&mut h);
        assert!(quick_mask_on(&h), "{name}: the next Q toggles Quick Mask");
    }
}

#[test]
fn tab_moves_to_the_other_field_and_keeps_q_away() {
    let mut h = opacity_fill_harness();
    type_into(&mut h, "Opacity", "40");
    press(&mut h, Key::Tab, Modifiers::NONE);
    assert_eq!(focused_field(&h), Some("Fill"), "Tab goes on to Fill");
    press_q(&mut h);
    assert!(!quick_mask_on(&h), "Q in the field is no shortcut");
    assert_eq!(focused_field(&h), Some("Fill"), "the field keeps the focus");
}
