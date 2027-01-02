//! ZigZag sliders, typed values and old dialog settings agree with the numbers sent to the filter (#32476).

use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue};
use egui::{Event, Key, Modifiers, PointerButton, accesskit::Role, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::filter_dialog::{command_params, open};
use crate::new_doc_remember_tests::{app, harness};
use crate::new_layer_ui::testing::fields;

const ZIGZAG: &str = "filter.distort.zigZag";

#[test]
fn the_sliders_run_with_the_displayed_numbers_and_remember_them() {
    let mut app = app();
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width":64,"height":48,"background":"white"})).unwrap();
    let mut h = harness(app);
    let id = open(h.state_mut(), ZIGZAG).unwrap();
    h.run_steps(4);
    for (key, label) in [("amount", "Amount"), ("ridges", "Ridges")] {
        let track = h.get_by_role_and_label(Role::Slider, label).rect();
        let pos = track.left_center() + vec2(track.width() * 0.378, 0.0);
        let before = fields(h.state(), id).number(key).unwrap();
        h.event(Event::PointerMoved(pos));
        h.run_steps(1);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(1);
        }
        h.run_steps(2);
        let value = fields(h.state(), id).number(key).unwrap();
        assert_ne!(value, before);
        assert_eq!(value.fract(), 0.0, "{key}: {value}");
        let text = h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().value().unwrap();
        assert_eq!(text.trim_end_matches('%').trim(), value.to_string());
    }
    let sent = command_params(ZIGZAG, fields(h.state(), id));
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    let (_, last) = photocraft_engine::filters::last_filter(&h.state().session).unwrap();
    let next = open(h.state_mut(), ZIGZAG).unwrap();
    for key in ["amount", "ridges"] {
        assert_eq!(last[key].as_f64(), sent[key].as_f64());
        assert_eq!(fields(h.state(), next).number(key), sent[key].as_f64());
    }
    h.run_steps(4);
    for (key, label, typed, expected) in [("amount", "Amount", "-12.5", -13.0), ("ridges", "Ridges", "2.5", 3.0)] {
        h.get_by_role_and_label(Role::SpinButton, label).click();
        h.run_steps(1);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(Event::Text(typed.into()));
        h.run_steps(2);
        h.key_press(Key::Tab);
        h.run_steps(3);
        assert_eq!(command_params(ZIGZAG, fields(h.state(), next))[key].as_f64(), Some(expected));
    }
}

#[test]
fn old_fractions_are_sent_as_displayed() {
    let saved = DialogFields::from_pairs([("amount", FieldValue::Number(-42.98)), ("ridges", FieldValue::Number(13.333))]);
    let sent = command_params(ZIGZAG, &saved);
    assert_eq!(sent["amount"].as_f64(), Some(-43.0));
    assert_eq!(sent["ridges"].as_f64(), Some(13.0));
}
