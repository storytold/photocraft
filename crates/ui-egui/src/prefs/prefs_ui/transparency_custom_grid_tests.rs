//! #25994: the two Custom… pickers and either grid swatch edit the displayed pair in the Preferences draft.

use super::{H, combo, open_list, window};
use crate::color_picker_ui::{self, PickWindow};
use crate::prefs_ui::apply_window;
use craft::ui::dialog::DialogId;
use craft::ui::runtime::frame::take_output;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs::{CheckerColors, TransparencyAndGamut};
use serde_json::json;

fn prefs_window(choice: &str) -> H {
    let choice = choice.to_owned();
    window(move |app| {
        app.run(
            "prefs.set",
            json!({"values": {"transparencyAndGamut.gridColors": choice, "transparencyAndGamut.customLight": "#123456", "transparencyAndGamut.customDark": "#abcdef"}}),
        ).unwrap();
    })
}

fn saved(h: &H) -> &TransparencyAndGamut {
    &h.state().session.prefs().transparency_and_gamut
}

fn choose_custom(h: &mut H) {
    open_list(h);
    h.get_by_role_and_label(Role::ListBoxOption, "Custom…").click();
    h.run_steps(4);
}

fn picker(h: &H, color: &str) -> DialogId {
    assert!(color_picker_ui::window_picker_open(h.state(), PickWindow::Preferences));
    assert!(h.query_all_by_role(Role::Dialog).any(|node| node.accesskit_node().label().as_deref() == Some("Color Picker (Transparency Grid Color)")));
    let id = h.state().top_dialog().expect("picker");
    let current = color_picker_ui::testing::current(h.state(), id).expect("picker color");
    assert_eq!(color_picker_ui::rgb_hex(current.color), color);
    id
}

fn accept(h: &mut H, id: DialogId, color: &str) {
    color_picker_ui::testing::set_color(h.state_mut(), id, color);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
}

fn escape(h: &mut H) {
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(!color_picker_ui::window_picker_open(h.state(), PickWindow::Preferences));
}

fn type_light_hex(h: &mut H, digits: &str) {
    h.get_by_role_and_label(Role::TextInput, "Custom light").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(digits.to_owned()));
    h.run_steps(2);
}

fn shown(h: &H) -> TransparencyAndGamut {
    crate::prefs_ui::transparency_grid_preview(h.state()).expect("Preferences is open")
}

/// Runs four frames; whether one of them announced the switch to Custom.
fn announces_custom(h: &mut H) -> bool {
    let mut said = false;
    for _ in 0..4 {
        h.run_steps(1);
        said |= take_output(&h.ctx).announcements.iter().any(|text| text == "Grid colors is now Custom.");
    }
    said
}

fn apply(h: &mut H) {
    apply_window(h.state_mut()).unwrap();
    h.run_steps(3);
}

#[test]
fn custom_edits_the_current_preset_in_order_and_only_applies_with_preferences() {
    let mut h = prefs_window("dark");
    let original = saved(&h).clone();
    choose_custom(&mut h);
    let first = picker(&h, "#333333");
    assert!(apply_window(h.state_mut()).is_err(), "Apply waits for the nested picker");
    accept(&mut h, first, "#234567");
    let second = picker(&h, "#666666");
    assert_ne!(first, second, "the second color has its own picker");
    accept(&mut h, second, "#987654");
    assert!(!color_picker_ui::window_picker_open(h.state(), PickWindow::Preferences));
    assert_eq!(combo(&h).accesskit_node().value().as_deref(), Some("Custom…"));
    assert_eq!(saved(&h), &original, "the two answers belong to the draft until Apply");
    apply(&mut h);
    assert_eq!(saved(&h).grid_colors, CheckerColors::Custom);
    assert_eq!(saved(&h).colors(), [[0x23, 0x45, 0x67], [0x98, 0x76, 0x54]]);
}

#[test]
fn cancel_first_keeps_settings_and_cancel_second_keeps_the_first_color() {
    let mut h = prefs_window("blue");
    let original = saved(&h).clone();
    choose_custom(&mut h);
    let first = picker(&h, "#ffffff");
    color_picker_ui::testing::set_color(h.state_mut(), first, "#345678");
    escape(&mut h);
    assert_eq!(combo(&h).accesskit_node().value().as_deref(), Some("Blue"));
    apply(&mut h);
    assert_eq!(saved(&h), &original);

    choose_custom(&mut h);
    let first = picker(&h, "#ffffff");
    accept(&mut h, first, "#345678");
    let second = picker(&h, "#cce0f8");
    color_picker_ui::testing::set_color(h.state_mut(), second, "#654321");
    escape(&mut h);
    assert_eq!(combo(&h).accesskit_node().value().as_deref(), Some("Custom…"));
    apply(&mut h);
    assert_eq!(saved(&h).colors(), [[0x34, 0x56, 0x78], [0xcc, 0xe0, 0xf8]]);

    // Choosing Custom… again opens the first picker at the new custom color.
    choose_custom(&mut h);
    picker(&h, "#345678");
    escape(&mut h);
}

#[test]
fn each_swatch_shows_the_preset_and_only_its_accepted_edit_changes_the_pair() {
    for (label, start, expected) in [("Custom light", "#333333", [[0x24, 0x68, 0xac], [0x66; 3]]), ("Custom dark", "#666666", [[0x33; 3], [0x24, 0x68, 0xac]])]
    {
        let mut h = prefs_window("dark");
        let original = saved(&h).clone();
        for (swatch, hex) in [("Custom light", "#333333"), ("Custom dark", "#666666")] {
            let well = h.get_by_role_and_label(Role::ColorWell, swatch);
            let value = well.accesskit_node().value().unwrap_or_default();
            assert!(value.starts_with(hex), "{swatch} shows {value}");
        }
        h.get_by_role_and_label(Role::ColorWell, label).click();
        h.run_steps(4);
        let id = picker(&h, start);
        color_picker_ui::testing::set_color(h.state_mut(), id, "#bbbbbb");
        escape(&mut h);
        apply(&mut h);
        assert_eq!(saved(&h), &original);

        h.get_by_role_and_label(Role::ColorWell, label).click();
        h.run_steps(4);
        let id = picker(&h, start);
        accept(&mut h, id, "#2468ac");
        assert!(!color_picker_ui::window_picker_open(h.state(), PickWindow::Preferences), "a single swatch opens just one picker");
        apply(&mut h);
        assert_eq!(saved(&h).grid_colors, CheckerColors::Custom);
        assert_eq!(saved(&h).colors(), expected);
    }
}

#[test]
fn existing_hex_input_also_edits_the_shown_pair() {
    let mut h = prefs_window("dark");
    type_light_hex(&mut h, "2468ac");
    assert_eq!(shown(&h).grid_colors, CheckerColors::Dark, "a preset stays until the value is committed");
    assert!(!announces_custom(&mut h));
    // Only the press: a queued release would run a second frame, and the app drains the first one's announcements.
    h.event(egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
    assert!(announces_custom(&mut h), "the dropdown changed away from focus");
    assert!(!color_picker_ui::window_picker_open(h.state(), PickWindow::Preferences));
    apply(&mut h);
    assert_eq!(saved(&h).grid_colors, CheckerColors::Custom);
    assert_eq!(saved(&h).colors(), [[0x24, 0x68, 0xac], [0x66; 3]]);
}

#[test]
fn typed_hex_previews_while_custom_is_active_and_escape_saves_nothing() {
    let mut h = prefs_window("custom");
    let original = saved(&h).clone();
    type_light_hex(&mut h, "2468ac");
    assert_eq!(shown(&h).colors(), [[0x24, 0x68, 0xac], [0xab, 0xcd, 0xef]], "the canvas follows the typing");
    assert!(!announces_custom(&mut h), "Custom was already chosen");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(!crate::prefs_ui::window_open(h.state()), "Escape cancels Preferences");
    assert_eq!(saved(&h), &original);
}

#[test]
fn a_preset_saved_while_the_first_picker_is_open_does_not_mix_into_the_pair() {
    let mut h = prefs_window("dark");
    choose_custom(&mut h);
    let first = picker(&h, "#333333");
    h.state_mut().run("prefs.set", json!({"values": {"transparencyAndGamut.gridColors": "blue"}})).unwrap();
    h.run_steps(3);
    assert_eq!(shown(&h).grid_colors, CheckerColors::Blue, "the unedited draft follows the saved preset");
    accept(&mut h, first, "#234567");
    picker(&h, "#666666");
    escape(&mut h);
    assert_eq!(shown(&h).colors(), [[0x23, 0x45, 0x67], [0x66; 3]]);
}

#[test]
fn a_custom_color_saved_while_the_other_swatch_is_picked_is_kept() {
    let mut h = prefs_window("custom");
    h.get_by_role_and_label(Role::ColorWell, "Custom light").click();
    h.run_steps(4);
    let id = picker(&h, "#123456");
    h.state_mut().run("prefs.set", json!({"values": {"transparencyAndGamut.customDark": "#654321"}})).unwrap();
    h.run_steps(3);
    accept(&mut h, id, "#2468ac");
    apply(&mut h);
    assert_eq!(saved(&h).colors(), [[0x24, 0x68, 0xac], [0x65, 0x43, 0x21]]);
}
