//! Surface Blur gives Threshold a unit without adding it to the limits of an alert (#32142).

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::new_doc_remember_tests::{app, harness};
use crate::new_layer_ui::testing::fields;

#[test]
fn threshold_speaks_in_levels_and_still_takes_plain_numbers() {
    check_threshold("filter.blur.surfaceBlur");
}

#[test]
fn new_filter_layer_threshold_also_keeps_the_alert_bounds_plain() {
    check_threshold("layer.newFilterLayer.blur.surfaceBlur");
}

fn check_threshold(command: &str) {
    let mut app = app();
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 60, "height": 40, "background": "#808080"})).unwrap();
    let mut h = harness(app);
    crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
    let id = crate::filter_dialog::open(h.state_mut(), command).unwrap();
    h.run_steps(4);

    for (typed, kept) in [("42", 42.0), ("300", 255.0)] {
        let field = h.get_by_role_and_label(Role::SpinButton, "Threshold");
        assert!(field.accesskit_node().value().unwrap().ends_with("levels"));
        field.click();
        h.run_steps(1);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(Event::Text(typed.into()));
        h.run_steps(1);
        h.key_press(Key::Tab);
        h.run_steps(3);
        assert_eq!(fields(h.state(), id).number("threshold"), Some(kept));
    }

    let dialogs = h.state().framework.dialogs.open_dialogs();
    let alert = dialogs.iter().find_map(|d| d.fields.as_ref()?.get("message")?.as_str()).unwrap();
    assert!(alert.contains("between 2 and 255") && !alert.contains("levels"), "{alert}");
}

#[test]
fn surface_blur_ignores_typed_separators_without_replacing_the_selection() {
    for region in ["en-US", "de-DE"] {
        let mut app = app();
        app.framework.use_number_region(region);
        let input = craft::ui::runtime::frame::FrameInput::new(Default::default()).host(std::sync::Arc::clone(app.framework.host()));
        craft::ui::runtime::frame::set_input(app.ctx(), input);
        app.run("file.new", json!({"width": 60, "height": 40})).unwrap();
        let mut h = harness(app);
        crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
        let id = crate::filter_dialog::open(h.state_mut(), "filter.blur.surfaceBlur").unwrap();
        h.run_steps(4);
        for (label, key) in [("Radius", "radius"), ("Threshold", "threshold")] {
            for separator in [".", ","] {
                let field = || h.get_by_role_and_label(Role::SpinButton, label);
                let before = field().accesskit_node().value();
                field().click();
                h.run_steps(1);
                h.key_press_modifiers(Modifiers::COMMAND, Key::A);
                h.event(Event::Text(separator.into()));
                h.run_steps(1);
                assert_eq!(h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().value(), before);
                for text in ["3", separator, "6"] {
                    h.event(Event::Text(text.into()));
                    h.run_steps(1);
                }
                h.key_press(Key::Tab);
                h.run_steps(3);
                assert_eq!(fields(h.state(), id).number(key), Some(36.0), "{region} {key} {separator}");
            }
        }
    }
}
