use craft::ui::dialog::{DialogId, StackDialog, StandardPrompt};
use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::new_doc_remember_tests::{AppHarness, app, harness};
use crate::new_layer_ui::testing::fields;

fn open_lens_blur() -> (AppHarness, DialogId) {
    let mut app = app();
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    let mut h = harness(app);
    crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
    let id = crate::filter_dialog::open(h.state_mut(), "filter.blur.lensBlur").unwrap();
    h.run_steps(4);
    (h, id)
}

fn type_value(h: &mut AppHarness, label: &str, value: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(value.into()));
    h.run_steps(1);
}

#[test]
fn lens_blur_tab_reports_the_fields_plain_limits_and_returns_focus() {
    let (mut h, id) = open_lens_blur();
    // Focal Distance only takes input with a depth source.
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "depthMap", json!("transparency")).unwrap();
    h.run_steps(3);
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
        type_value(&mut h, label, if key == "rotation" { "-30" } else { "9999" });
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

#[test]
fn lens_blur_clicking_another_field_returns_focus_to_the_corrected_field() {
    let (mut h, id) = open_lens_blur();
    // Both rows use the same bounds, including once Radius has already been clamped.
    for _ in 0..2 {
        type_value(&mut h, "Radius", "9999");
        h.get_by_role_and_label(Role::SpinButton, "Blade Curvature").click();
        h.run_steps(4);
        assert_eq!(h.state().framework.dialogs.open_dialogs().len(), 2);
        h.get_by_role_and_label(Role::Label, "A value between 0 and 100 is required. Closest value inserted.");
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert!(h.get_by_role_and_label(Role::SpinButton, "Radius").is_focused());
        assert_eq!(fields(h.state(), id).number("radius"), Some(100.0));
    }
}

#[test]
fn lens_blur_a_field_left_unchanged_does_not_take_the_focus_back_from_the_edited_one() {
    let (mut h, id) = open_lens_blur();
    // Radius only has the keyboard; Blade Curvature is then clicked and edited in the passes that follow.
    h.get_by_role_and_label(Role::SpinButton, "Radius").click();
    h.run_steps(1);
    h.get_by_role_and_label(Role::SpinButton, "Blade Curvature").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("9999".into()));
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().framework.dialogs.open_dialogs().len(), 2);
    h.get_by_role_and_label(Role::Label, "A value between 0 and 100 is required. Closest value inserted.");
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Blade Curvature").is_focused());
    assert_eq!(fields(h.state(), id).number("bladeCurvature"), Some(100.0));
}

#[test]
fn lens_blur_a_slider_edit_does_not_bind_the_row_to_the_text_field_focused_before() {
    let (mut h, id) = open_lens_blur();
    // Radius has the keyboard; the Blade Curvature slider then edits its row.
    h.get_by_role_and_label(Role::SpinButton, "Radius").click();
    h.run_steps(2);
    h.query_all_by_role(Role::Slider)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == "Blade Curvature"))
        .expect("the Blade Curvature slider")
        .focus();
    h.run_steps(2);
    h.key_press(Key::ArrowRight);
    h.run_steps(4);
    type_value(&mut h, "Blade Curvature", "9999");
    h.key_press(Key::Tab);
    h.run_steps(4);
    assert_eq!(h.state().framework.dialogs.open_dialogs().len(), 2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Blade Curvature").is_focused());
    assert_eq!(fields(h.state(), id).number("bladeCurvature"), Some(100.0));
}

#[test]
fn lens_blur_reopening_does_not_restore_focus_from_a_cancelled_range_prompt() {
    let (mut h, id) = open_lens_blur();
    let edited = "Blade Curvature";
    assert!(!h.get_by_role_and_label(Role::SpinButton, edited).is_focused());
    type_value(&mut h, edited, "9999");
    h.key_press(Key::Tab);
    h.run_steps(4);
    let prompt = h.state().framework.dialogs.get::<StandardPrompt>().expect("a Lens Blur range prompt").id();
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    assert!(!h.state().framework.dialogs.stack().contains(prompt));
    assert_eq!(crate::filter_dialog::open(h.state_mut(), "filter.blur.lensBlur").unwrap(), id);
    h.run_steps(4);
    assert!(!h.get_by_role_and_label(Role::SpinButton, edited).is_focused());
}
