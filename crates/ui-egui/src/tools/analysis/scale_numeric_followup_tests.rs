//! #19180: strict numeric insertion, legacy display-only clamping and four-place localized bounds.
use super::scale_field_ranges_tests::{alert, dismiss_alert, fields, input, localized, open, type_and_tab, ungrouped_alert};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

#[test]
fn scale_number_fields_drop_letters_and_expression_operators_from_typed_and_pasted_input() {
    for paste in [false, true] {
        let mut h = open(400, 300, None);
        for (name, text, expected) in [("Pixel Length", "1e3", 13.0), ("Logical Length", "a2+e3*", 23.0)] {
            input(&h, Role::SpinButton, name).click();
            h.run_steps(2);
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            h.event(if paste { egui::Event::Paste(text.into()) } else { egui::Event::Text(text.into()) });
            h.run_steps(1);
            h.key_press(egui::Key::Tab);
            h.run_steps(4);
            let key = if name == "Pixel Length" { "pixelLength" } else { "logicalLength" };
            assert_eq!(fields(&h).number(key), Some(expected), "{name}, paste {paste}");
            assert_eq!(alert(&h), None, "letters are not parsed and then rejected");
        }
        type_and_tab(&mut h, Role::SpinButton, "Logical Length", &localized("2.125"));
        assert_eq!(fields(&h).number("logicalLength"), Some(2.125));
        type_and_tab(&mut h, Role::SpinButton, "Pixel Length", "-3");
        assert_eq!(fields(&h).number("pixelLength"), Some(1.0), "minus still reaches the established range handling");
        assert!(alert(&h).is_some());
    }
}

#[test]
fn legacy_pixel_length_is_visibly_bounded_but_untouched_ok_retains_its_script_value() {
    for length in [1000.0, 10001.0] {
        let mut h = open(400, 300, Some(json!({"pixelLength": length, "logicalLength": 2.123456, "units": "cm"})));
        assert_eq!(input(&h, Role::SpinButton, "Pixel Length").accesskit_node().value().as_deref(), Some("500"));
        assert_eq!(fields(&h).number("pixelLength"), Some(length));
        let steps = h.state().session.active().unwrap().history.past_len();
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
        let doc = h.state().session.active().unwrap();
        assert_eq!(doc.doc.measurement.scale.pixel_length, length);
        assert_eq!(doc.doc.measurement.scale.logical_length, 2.123456);
        assert_eq!(doc.history.past_len(), steps, "displaying the clamped value makes no document edit");
    }
}

#[test]
fn editing_a_clamped_pixel_length_commits_only_the_new_field_value() {
    let mut h = open(400, 300, Some(json!({"pixelLength": 1000.0, "logicalLength": 2.123456, "units": "cm"})));
    type_and_tab(&mut h, Role::SpinButton, "Pixel Length", "13");
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    let scale = &h.state().session.active().unwrap().doc.measurement.scale;
    assert_eq!(scale.pixel_length, 13.0);
    assert_eq!(scale.logical_length, 2.123456);
}

#[test]
fn logical_alert_pads_both_bounds_without_changing_direct_engine_precision() {
    let mut h = open(400, 300, None);
    for typed in ["0", "10001"] {
        type_and_tab(&mut h, Role::SpinButton, "Logical Length", typed);
        let message = alert(&h).expect("range alert");
        assert_eq!(
            ungrouped_alert(&message),
            format!("A number between {} and {} is required. Closest value inserted.", localized("0.0001"), localized("10000.0000"))
        );
        dismiss_alert(&mut h);
    }
    h.state_mut().run("image.analysis.setMeasurementScale", json!({"pixelLength":10001.0, "logicalLength":2.123456,"units":"mm"})).unwrap();
    let scale = &h.state().session.active().unwrap().doc.measurement.scale;
    assert_eq!((scale.pixel_length, scale.logical_length), (10001.0, 2.123456));
}
