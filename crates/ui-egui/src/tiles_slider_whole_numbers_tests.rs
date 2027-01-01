//! Tiles uses the whole numbers shown in its two fields (#32174).

use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::filter_dialog::{command_params, open};
use crate::new_doc_remember_tests::{app, harness};
use crate::new_layer_ui::testing::fields;

const TILES: &str = "filter.stylize.tiles";

#[test]
fn clicking_either_slider_sets_a_whole_value_and_ok_remembers_it() {
    let mut app = app();
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    let mut h = harness(app);
    let id = open(h.state_mut(), TILES).unwrap();
    h.run_steps(4);
    for (key, label) in [("count", "Number Of Tiles"), ("maxOffset", "Maximum Offset")] {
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
        assert_ne!(value, before, "{key}");
        assert_eq!(value.fract(), 0.0, "{key}: {value}");
        let field = h.get_by_role_and_label(Role::SpinButton, label);
        let text = field.accesskit_node().value().unwrap();
        assert_eq!(text.trim_end_matches('%').trim(), value.to_string(), "{key}");
    }
    let sent = command_params(TILES, fields(h.state(), id));
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    let next = open(h.state_mut(), TILES).unwrap();
    for key in ["count", "maxOffset"] {
        assert_eq!(fields(h.state(), next).number(key), sent[key].as_f64());
    }
}

#[test]
fn ok_rounds_fractions_saved_by_older_tiles_dialogs() {
    let saved = DialogFields::from_pairs([("count", FieldValue::Number(71.92)), ("maxOffset", FieldValue::Number(37.105))]);
    let sent = command_params(TILES, &saved);
    assert_eq!(sent["count"], json!(72.0));
    assert_eq!(sent["maxOffset"], json!(37.0));
}
