//! #32452: leaving an emptied Wave number field shows an alert naming its range without a unit and restores the
//! previous value without applying.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services, filter_dialog};

const WAVE: &str = "filter.distort.wave";

fn open_dialog(command: &str) -> (Harness<'static, Box<PhotocraftApp>>, DialogId, usize) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let steps = app.session.active().unwrap().history.entries().len();
    let id = filter_dialog::open(&mut app, command).expect("dialog opens");
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, id, steps)
}

fn clear_field(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    h.run_steps(2);
}

fn alert_messages(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

#[test]
fn clearing_any_wave_number_field_and_pressing_tab_alerts_with_its_range() {
    let (mut h, id, steps) = open_dialog(WAVE);
    let ctx = h.state().ctx().clone();
    for (key, value) in [("generators", 7), ("wavelengthMin", 15), ("wavelengthMax", 200), ("amplitudeMin", 12), ("amplitudeMax", 45)] {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, json!(value)).unwrap();
    }
    h.run_steps(2);

    for (label, key, previous, low, high) in [
        ("Generators", "generators", 7.0, 1, 999),
        ("Wavelength Min", "wavelengthMin", 15.0, 1, 998),
        ("Wavelength Max", "wavelengthMax", 200.0, 2, 999),
        ("Amplitude Min", "amplitudeMin", 12.0, 1, 998),
        ("Amplitude Max", "amplitudeMax", 45.0, 1, 999),
    ] {
        clear_field(&mut h, label);
        h.key_press(Key::Tab);
        h.run_steps(4);

        h.get_by_role_and_label(Role::AlertDialog, tl!("Wave"));
        let expected = format!("Invalid numeric entry. A value between {low} and {high} is required. Previous value inserted.");
        assert_eq!(alert_messages(&h), [expected], "{label}: alert names the field's own range without a unit");
        let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Wave stays open").fields();
        assert_eq!(fields.number(key), Some(previous), "{label}: previous value is restored");
        assert_eq!(h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().numeric_value(), Some(previous));

        h.key_press(Key::Enter);
        h.run_steps(4);
        assert_eq!(h.state().framework.dialogs.open_dialogs().len(), 1, "{label}: Enter closes the alert only");
    }
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "nothing was applied");
}

#[test]
fn clicking_ok_over_an_emptied_wave_field_alerts_without_applying() {
    let (mut h, id, steps) = open_dialog(WAVE);
    let ctx = h.state().ctx().clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "generators", json!(9)).unwrap();
    h.run_steps(2);

    clear_field(&mut h, "Generators");
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);

    h.get_by_role_and_label(Role::AlertDialog, tl!("Wave"));
    assert_eq!(alert_messages(&h), ["Invalid numeric entry. A value between 1 and 999 is required. Previous value inserted."]);
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Wave stays open").fields();
    assert_eq!(fields.number("generators"), Some(9.0));
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "nothing was applied");
}

#[test]
fn clicking_cancel_over_an_emptied_wave_field_closes_cleanly_without_phantom_alert() {
    let (mut h, _id, steps) = open_dialog(WAVE);
    clear_field(&mut h, "Generators");
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);

    assert!(h.state().framework.dialogs.open_dialogs().is_empty(), "Cancel closes Wave with no alert");
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "nothing was applied");

    filter_dialog::open(h.state_mut(), WAVE).expect("Wave reopens");
    h.run_steps(4);
    assert!(alert_messages(&h).is_empty(), "reopening Wave shows no phantom alert");
}

#[test]
fn alt_reset_over_an_emptied_wave_field_shows_no_previous_value_alert() {
    let (mut h, id, steps) = open_dialog(WAVE);
    let ctx = h.state().ctx().clone();
    let opening = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Wave is open").fields().number("generators");
    assert!(opening.is_some_and(|value| value != 9.0), "the dialog opens with a value other than the one set");
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "generators", json!(9)).unwrap();
    h.run_steps(2);

    clear_field(&mut h, "Generators");
    h.get_by_role_and_label(Role::Button, "Cancel").click_modifiers(Modifiers::ALT);
    h.run_steps(4);

    assert!(alert_messages(&h).is_empty(), "the reset field is not said to hold its previous value");
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Wave stays open").fields();
    assert_eq!(fields.number("generators"), opening, "Alt + Reset put the opening value back");
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "nothing was applied");
}

#[test]
fn out_of_range_wave_number_clamps_with_its_own_range_alert() {
    let (mut h, id, steps) = open_dialog(WAVE);
    h.get_by_role_and_label(Role::SpinButton, "Wavelength Max").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("0".into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);

    h.get_by_role_and_label(Role::AlertDialog, tl!("Wave"));
    assert_eq!(alert_messages(&h), ["A value between 2 and 999 is required. Closest value inserted."]);
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Wave stays open").fields();
    assert_eq!(fields.number("wavelengthMax"), Some(2.0));
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "nothing was applied");
}

#[test]
fn shared_form_dialog_still_restores_emptied_field_silently_on_tab() {
    let (mut h, id, _steps) = open_dialog("filter.blur.gaussianBlur");
    let before = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Gaussian Blur open").fields().number("radius").unwrap();
    clear_field(&mut h, "Radius");
    h.key_press(Key::Tab);
    h.run_steps(4);

    assert!(alert_messages(&h).is_empty(), "other shared-form dialogs keep silent Tab restore");
    let after = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Gaussian Blur open").fields().number("radius");
    assert_eq!(after, Some(before));
}
