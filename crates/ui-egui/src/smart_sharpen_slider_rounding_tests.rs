//! Smart Sharpen uses the displayed slider steps without quantizing untouched smart filters (#32034).
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::filter_dialog::{command_params, open, open_smart_edit};
use crate::new_doc_remember_tests::{AppHarness, app, harness};
use crate::new_layer_ui::testing::fields;

const COMMAND: &str = "filter.sharpen.smartSharpen";

fn document() -> AppHarness {
    let mut app = app();
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    let mut h = harness(app);
    crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn slide(h: &mut AppHarness, label: &str) {
    let track = h.get_by_role_and_label(Role::Slider, label).rect();
    let start = track.left_center() + vec2(track.width() * 0.571, 0.0);
    for (pressed, pos) in [(true, start), (false, start + vec2(12.0, 0.0))] {
        h.event(Event::PointerMoved(pos));
        h.run_steps(1);
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
}

#[test]
fn sliders_send_the_numbers_in_the_fields() {
    let mut h = document();
    let id = open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    for (key, label, scale) in [("amount", "Amount", 1.0), ("radius", "Radius", 10.0), ("reduceNoise", "Reduce Noise", 1.0)] {
        let before = fields(h.state(), id).number(key).unwrap();
        slide(&mut h, label);
        let value = command_params(COMMAND, fields(h.state(), id))[key].as_f64().unwrap();
        assert_ne!(value, before, "{key}");
        assert_eq!((value * scale).fract(), 0.0, "{key}: {value}");
        let field = h.get_by_role_and_label(Role::SpinButton, label);
        let shown = field.accesskit_node().value().unwrap();
        assert_eq!(shown.split([' ', '%']).next().unwrap().parse::<f64>().unwrap(), value, "{key}");
    }
}

#[test]
fn typed_radius_rounds_half_tenths_up_in_the_field_and_command() {
    let mut h = document();
    let id = open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    for (text, expected) in [("2.54", 2.5), ("2.55", 2.6), ("3.15", 3.2)] {
        h.get_by_role_and_label(Role::SpinButton, "Radius").click();
        h.run_steps(1);
        h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
        h.event(Event::Text(text.into()));
        h.run_steps(1);
        h.key_press(egui::Key::Tab);
        h.run_steps(4);
        let field = h.get_by_role_and_label(Role::SpinButton, "Radius");
        assert_eq!(field.accesskit_node().numeric_value(), Some(expected), "displayed after typing {text}");
        assert_eq!(command_params(COMMAND, fields(h.state(), id))["radius"].as_f64(), Some(expected), "applied after typing {text}");
    }
}

#[test]
fn fractions_from_an_older_dialog_run_at_the_shown_precision() {
    let mut h = document();
    let key = SaveKey::named(crate::dialogs::params::memory_scope(COMMAND));
    let saved =
        DialogFields::from_pairs([("amount", FieldValue::Number(497.81)), ("radius", FieldValue::Number(57.14)), ("reduceNoise", FieldValue::Number(34.73))]);
    set_saved_value::<Option<DialogFields>>(h.state().ctx(), &key, Some(saved));
    let id = open(h.state_mut(), COMMAND).unwrap();
    let check = |h: &AppHarness, stage: &str| {
        let sent = command_params(COMMAND, fields(h.state(), id));
        for (key, expected) in [("amount", 498.0), ("radius", 57.1), ("reduceNoise", 35.0)] {
            assert_eq!(sent[key].as_f64(), Some(expected), "{key} {stage}");
        }
    };
    check(&h, "before the first frame");
    h.run_steps(4);
    check(&h, "after drawing");
}

#[test]
fn filter_layer_dialogs_keep_their_slider_precision() {
    let new_layer = format!("{}sharpen.smartSharpen", photocraft_engine::filter_layer::NEW_PREFIX);
    let mut h = document();
    let id = open(h.state_mut(), &new_layer).unwrap();
    h.run_steps(4);
    slide(&mut h, "Amount");
    let value = command_params(&new_layer, fields(h.state(), id))["amount"].as_f64().unwrap();
    assert_ne!(value.fract(), 0.0, "New Filter Layer: {value}");

    let mut h = document();
    let made = h.state_mut().run(&new_layer, json!({})).unwrap();
    let layer = photocraft_doc::LayerId(made["layer"].as_u64().unwrap());
    let id = crate::filter_layer_dialog::open(h.state_mut(), layer).unwrap().unwrap();
    h.run_steps(4);
    slide(&mut h, "Amount");
    let value = command_params(COMMAND, fields(h.state(), id))["amount"].as_f64().unwrap();
    assert_ne!(value.fract(), 0.0, "the layer's editor: {value}");
}

#[test]
fn editing_one_smart_filter_slider_keeps_the_other_recorded_fractions() {
    let mut h = document();
    let saved = json!({"amount": 152.25, "radius": 1.234, "reduceNoise": 16.75});
    let id = open_smart_edit(h.state_mut(), COMMAND, saved.as_object().unwrap(), Value::Null).unwrap();
    h.run_steps(4);
    let sent = command_params(COMMAND, fields(h.state(), id));
    for key in ["amount", "radius", "reduceNoise"] {
        assert_eq!(sent[key], saved[key], "{key}");
    }
    slide(&mut h, "Radius");
    let edited = command_params(COMMAND, fields(h.state(), id));
    assert_eq!(edited["amount"], saved["amount"]);
    assert_eq!(edited["reduceNoise"], saved["reduceNoise"]);
    let radius = edited["radius"].as_f64().unwrap();
    assert_ne!(edited["radius"], saved["radius"]);
    assert_eq!((radius * 10.0).fract(), 0.0);
}
