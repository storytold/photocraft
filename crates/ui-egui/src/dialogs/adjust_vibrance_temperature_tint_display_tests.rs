use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

const RANGE_HELP: &str = "Minimum: -100, Maximum: 100";

#[test]
fn temperature_and_tint_properties_show_signed_unitless_values_and_describe_both_controls() {
    let mut harness = super::ui_tests::app_harness("vibrance", "rgb", 8);
    for (values, displayed) in [([25, -13], ["+25", "-13"]), ([0, 7], ["0", "+7"])] {
        harness.state_mut().run("layer.setAdjustment", json!({"temperature": values[0], "tint": values[1]})).unwrap();
        harness.run_steps(2);

        for ((label, expected), value) in ["Temperature", "Tint"].into_iter().zip(displayed).zip(values) {
            let field = harness.get_by_role_and_label(Role::SpinButton, label);
            assert_eq!(field.accesskit_node().value().as_deref(), Some(expected), "{label} text");
            assert_eq!(field.accesskit_node().numeric_value(), Some(f64::from(value)), "{label} numeric value");
            assert_eq!(field.accesskit_node().description().as_deref(), Some(RANGE_HELP), "{label} field help");
            let slider = harness.get_by_role_and_label(Role::Slider, label);
            assert_eq!(slider.accesskit_node().description().as_deref(), Some(RANGE_HELP), "{label} track help");
        }
    }
}
