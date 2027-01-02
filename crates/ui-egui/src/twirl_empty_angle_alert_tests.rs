//! #32305: leaving Twirl's Angle field empty shows one `"Twirl"` alert naming `-999` and `999` without a unit before
//! the previous value comes back, while other shared-form dialogs keep restoring emptied fields silently.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

const TWIRL: &str = "filter.distort.twirl";

fn open(command: &str) -> (App, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 60, "height": 40, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    let id = crate::filter_dialog::open(h.state_mut(), command).expect("the dialog opens");
    h.run_steps(4);
    (h, id)
}

fn value(h: &App, id: DialogId, key: &str) -> Option<f64> {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").fields().number(key)
}

fn alerts(h: &App) -> Vec<(String, String)> {
    let dialogs = h.state().framework.dialogs.open_dialogs();
    let messages = dialogs.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string));
    h.query_all_by_role(Role::AlertDialog).map(|n| n.accesskit_node().label().unwrap_or_default()).zip(messages).collect()
}

fn clear_spin_button(h: &mut App, label: &str) {
    h.get_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label)).unwrap().click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    h.run_steps(1);
}

#[test]
fn clearing_twirl_angle_and_pressing_tab_alerts_and_restores_previous_value() {
    let (mut h, id) = open(TWIRL);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "angle", json!(75)).unwrap();
    h.run_steps(2);
    let steps = h.state().session.active().unwrap().history.entries().len();

    clear_spin_button(&mut h, "Angle");
    h.key_press(Key::Tab);
    h.run_steps(3);

    let shown = alerts(&h);
    assert_eq!(shown.len(), 1, "one alert opens: {shown:?}");
    let (title, message) = &shown[0];
    assert_eq!(title, "Twirl");
    assert_eq!(message, "Invalid numeric entry. A value between -999 and 999 is required. Previous value inserted.");
    assert!(!message.contains('°'), "limits carry no degree unit: {message}");
    assert_eq!(value(&h, id, "angle"), Some(75.0), "previous value is restored");
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "nothing was applied");
}

#[test]
fn clicking_ok_over_emptied_twirl_angle_alerts_without_applying() {
    let (mut h, id) = open(TWIRL);
    let steps = h.state().session.active().unwrap().history.entries().len();

    clear_spin_button(&mut h, "Angle");
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);

    let shown = alerts(&h);
    assert_eq!(shown.len(), 1, "one alert opens: {shown:?}");
    assert_eq!(shown[0].0, "Twirl");
    assert_eq!(shown[0].1, "Invalid numeric entry. A value between -999 and 999 is required. Previous value inserted.");
    assert!(!shown[0].1.contains('°'), "limits carry no degree unit: {}", shown[0].1);
    assert_eq!(value(&h, id, "angle"), Some(50.0), "previous value is restored and Twirl stays open");
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "nothing was applied");
}

#[test]
fn cancelling_twirl_after_emptying_angle_leaves_no_phantom_alert_on_reopen() {
    let (mut h, _) = open(TWIRL);

    clear_spin_button(&mut h, "Angle");
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    assert_eq!(alerts(&h), [], "Cancel closes Twirl without showing an alert");

    let _ = crate::filter_dialog::open(h.state_mut(), TWIRL).expect("Twirl reopens");
    h.run_steps(4);
    assert_eq!(alerts(&h), [], "reopening Twirl shows no phantom alert");
}

#[test]
fn an_angle_set_from_outside_while_ok_is_held_drops_the_deferred_emptied_alert() {
    let (mut h, id) = open(TWIRL);

    clear_spin_button(&mut h, "Angle");
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect().center();
    h.event(egui::Event::PointerMoved(ok));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: ok, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "angle", json!(75)).unwrap();
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos: ok, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);

    assert_eq!(alerts(&h), [], "the emptied entry no longer stands, so no alert reports it");
}

#[test]
fn out_of_range_twirl_angle_still_clamps_with_range_alert() {
    let (mut h, id) = open(TWIRL);

    h.get_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Angle")).unwrap().click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("1500".into()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(3);

    assert_eq!(alerts(&h), [("Twirl".to_string(), "A value between -999 and 999 is required. Closest value inserted.".to_string())]);
    assert_eq!(value(&h, id, "angle"), Some(999.0));
}

#[test]
fn other_shared_form_dialogs_keep_restoring_emptied_fields_silently_on_tab() {
    let (mut h, id) = open("filter.distort.pinch");
    let before = value(&h, id, "amount");

    clear_spin_button(&mut h, "Amount");
    h.key_press(Key::Tab);
    h.run_steps(3);

    assert_eq!(alerts(&h), [], "Pinch stays silent on Tab after emptying Amount");
    assert_eq!(value(&h, id, "amount"), before, "Pinch restores its previous Amount");
}

#[test]
fn twirl_empty_angle_alert_title_is_translated() {
    let catalog = "\tTwirl…\tTourbillon…\n";
    crate::i18n::with_language(crate::i18n::fixture_lang("fr", catalog), || {
        let (mut h, _) = open(TWIRL);
        clear_spin_button(&mut h, "Angle");
        h.key_press(Key::Tab);
        h.run_steps(3);

        let shown = alerts(&h);
        assert_eq!(shown.len(), 1, "one alert opens: {shown:?}");
        assert_eq!(shown[0].0, "Tourbillon");
    });
}
