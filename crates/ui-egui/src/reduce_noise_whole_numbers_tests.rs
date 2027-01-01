//! #31744: Reduce Noise sends the whole values visible in its four fields.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::filter_dialog::{command_params, open, open_smart_edit};
use crate::new_doc_remember_tests::{AppHarness, app, harness};
use crate::new_layer_ui::testing::fields;

const COMMAND: &str = "filter.noise.reduceNoise";
const ROWS: [(&str, &str); 4] =
    [("strength", "Strength"), ("preserveDetails", "Preserve Details"), ("reduceColorNoise", "Reduce Color Noise"), ("sharpenDetails", "Sharpen Details")];

fn dialog(smart: bool) -> (AppHarness, DialogId) {
    let mut app = app();
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 48, "height": 48})).unwrap();
    let saved = DialogFields::from_pairs(ROWS.map(|(key, _)| (key, FieldValue::Number(if smart { 2.5 } else { 2.7 }))));
    let mut h = harness(app);
    let id = if smart {
        open_smart_edit(h.state_mut(), COMMAND, json!(saved).as_object().unwrap(), Value::Null)
    } else {
        let key = SaveKey::named(crate::dialogs::params::memory_scope(COMMAND));
        set_saved_value(&h.ctx, &key, Some(saved));
        open(h.state_mut(), COMMAND)
    };
    h.run_steps(4);
    (h, id.unwrap())
}

#[test]
fn remembered_fractions_and_sliders_send_the_number_shown() {
    for smart in [false, true] {
        let (mut h, id) = dialog(smart);
        for (key, label) in ROWS {
            let sent = |h: &AppHarness| command_params(COMMAND, fields(h.state(), id))[key].as_f64().unwrap();
            let shown = h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().value().unwrap();
            assert_eq!(shown.trim_end_matches('%').trim(), sent(&h).to_string(), "remembered {key}, smart={smart}");
            assert_eq!(sent(&h), 3.0, "remembered {key}, smart={smart}");
            let track = h.get_by_role_and_label(Role::Slider, label).rect();
            let pos = track.left_center() + vec2(track.width() * 0.673, 0.0);
            h.event(Event::PointerMoved(pos));
            h.run_steps(1);
            for pressed in [true, false] {
                h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
                h.run_steps(1);
            }
            h.run_steps(2);
            let value = fields(h.state(), id).number(key).unwrap();
            assert!(value > 3.0 && value.fract() == 0.0, "{label}: {value}");
            let field = h.get_by_role_and_label(Role::SpinButton, label);
            assert_eq!(field.accesskit_node().value().unwrap().trim_end_matches('%').trim(), sent(&h).to_string());
        }
    }
}

#[test]
fn arrows_step_by_one_and_tabbing_out_of_a_fraction_warns_and_rounds_up() {
    for (key, label) in ROWS {
        let (mut h, id) = dialog(false);
        h.get_by_role_and_label(Role::SpinButton, label).click();
        h.run_steps(1);
        for (arrow, expected) in [(Key::ArrowUp, 4.0), (Key::ArrowDown, 3.0)] {
            h.key_press(arrow);
            h.run_steps(3);
            assert_eq!(fields(h.state(), id).number(key), Some(expected), "{label}");
        }
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(Event::Text("2.5".into()));
        h.run_steps(1);
        h.key_press(Key::Tab);
        h.run_steps(3);
        assert_eq!(h.query_all_by_role(Role::AlertDialog).count(), 1, "{label}");
        let dialogs = h.state().framework.dialogs.open_dialogs();
        let message = dialogs.iter().find_map(|d| d.fields.as_ref()?.get("message")?.as_str()).unwrap();
        assert!(message.contains("An integer") && message.contains("Closest value inserted"), "{label}: {message}");
        assert_eq!(fields(h.state(), id).number(key), Some(3.0), "{label}");
    }
}
