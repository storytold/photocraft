use craft::ui::dialog::StandardPrompt;
use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::new_doc_remember_tests::{app, harness};
use crate::new_layer_ui::testing::fields;

#[test]
fn lens_blur_tab_reports_the_fields_plain_limits_and_returns_focus() {
    let mut app = app();
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    let mut h = harness(app);
    crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
    let id = crate::filter_dialog::open(h.state_mut(), "filter.blur.lensBlur").unwrap();
    h.run_steps(4);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Radius").accesskit_node().value().unwrap().ends_with(" px"));
    for (key, label, max) in [
        ("radius", "Radius", 100),
        ("focalDistance", "Blur Focal Distance", 255),
        ("rotation", "Rotation", 360),
        ("threshold", "Threshold", 255),
        ("bladeCurvature", "Blade Curvature", 100),
        ("brightness", "Brightness", 100),
        ("noise", "Amount", 100),
    ] {
        // The grouped layout calls Focal Distance “Blur Focal Distance” and Noise “Amount”.
        let label = match key {
            "focalDistance" if h.query_by_role_and_label(Role::SpinButton, label).is_none() => "Focal Distance",
            "noise" if h.query_by_role_and_label(Role::SpinButton, label).is_none() => "Noise",
            _ => label,
        };
        h.get_by_role_and_label(Role::SpinButton, label).click();
        h.run_steps(1);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(Event::Text(if key == "rotation" { "-30" } else { "9999" }.into()));
        h.run_steps(1);
        h.key_press(Key::Tab);
        h.run_steps(4);
        let dialogs = &h.state().framework.dialogs;
        assert_eq!(dialogs.open_dialogs().len(), 2, "{label}");
        let prompt = dialogs.get::<StandardPrompt>().expect("a Lens Blur range prompt");
        assert_eq!(prompt.shown_title(h.state().framework.host()), "Lens Blur");
        let text = format!("A value between 0 and {max} is required. Closest value inserted.");
        h.get_by_role_and_label(Role::Label, text.as_str());
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert!(h.get_by_role_and_label(Role::SpinButton, label).is_focused(), "{label}");
        let kept = if key == "rotation" { 0.0 } else { f64::from(max) };
        assert_eq!(fields(h.state(), id).number(key), Some(kept), "{label}");
    }
}
