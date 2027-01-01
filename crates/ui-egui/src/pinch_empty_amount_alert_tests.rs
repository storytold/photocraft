//! #31637: leaving Pinch's Amount field empty on Tab or OK shows an alert naming `-100` and `100`
//! under `"Pinch"` before restoring the previous value, while Cancel closes cleanly and other
//! shared-form dialogs keep their behaviour.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

const PINCH: &str = "filter.distort.pinch";
const INVALID_ENTRY_MESSAGE: &str = "Invalid numeric entry. A value between -100 and 100 is required. Previous value inserted.";
const RANGE_MESSAGE: &str = "A value between -100 and 100 is required. Closest value inserted.";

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

fn set(h: &mut App, id: DialogId, key: &str, amount: f64) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, json!(amount)).unwrap();
    h.run_steps(2);
}

fn focus_and_clear(h: &mut App, label: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.key_press(egui::Key::Backspace);
    h.run_steps(1);
}

fn type_into(h: &mut App, label: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
}

fn alerts(h: &App) -> Vec<(String, String)> {
    let dialogs = h.state().framework.dialogs.open_dialogs();
    let messages = dialogs.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string));
    h.query_all_by_role(Role::AlertDialog).map(|n| n.accesskit_node().label().unwrap_or_default()).zip(messages).collect()
}

fn journal_len(h: &App) -> usize {
    h.state().session.journal.len()
}

#[test]
fn tab_in_emptied_amount_shows_alert_and_restores_previous_value() {
    let (mut h, id) = open(PINCH);
    set(&mut h, id, "amount", 25.0);
    let history_before = journal_len(&h);

    focus_and_clear(&mut h, "Amount");
    h.key_press(egui::Key::Tab);
    h.run_steps(3);

    assert_eq!(alerts(&h), [("Pinch".to_string(), INVALID_ENTRY_MESSAGE.to_string())]);
    assert_eq!(value(&h, id, "amount"), Some(25.0));
    assert_eq!(journal_len(&h), history_before, "nothing was applied");
}

#[test]
fn clicking_ok_over_emptied_amount_alerts_without_applying() {
    let (mut h, id) = open(PINCH);
    set(&mut h, id, "amount", 25.0);
    let history_before = journal_len(&h);

    focus_and_clear(&mut h, "Amount");
    h.get_by_label("OK").click();
    h.run_steps(4);

    assert_eq!(alerts(&h), [("Pinch".to_string(), INVALID_ENTRY_MESSAGE.to_string())]);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some(), "Pinch stays open");
    assert_eq!(value(&h, id, "amount"), Some(25.0));
    assert_eq!(journal_len(&h), history_before, "nothing was applied");
}

#[test]
fn clicking_cancel_over_emptied_amount_closes_cleanly_without_phantom_alert() {
    let (mut h, id) = open(PINCH);
    focus_and_clear(&mut h, "Amount");
    h.get_by_label("Cancel").click();
    h.run_steps(4);

    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "Pinch closed");
    assert_eq!(alerts(&h), [], "Cancel over emptied Amount opens no alert");

    let reopened = crate::filter_dialog::open(h.state_mut(), PINCH).expect("Pinch reopens");
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(reopened).is_some());
    assert_eq!(alerts(&h), [], "reopening Pinch does not surface a stale alert");
}

#[test]
fn out_of_range_amount_clamps_with_range_alert() {
    for (typed, kept) in [("150", 100.0), ("-150", -100.0)] {
        let (mut h, id) = open(PINCH);
        type_into(&mut h, "Amount", typed);
        h.key_press(egui::Key::Tab);
        h.run_steps(3);

        assert_eq!(alerts(&h), [("Pinch".to_string(), RANGE_MESSAGE.to_string())], "{typed}");
        assert_eq!(value(&h, id, "amount"), Some(kept), "{typed}");
    }
}

#[test]
fn other_shared_form_dialog_keeps_silent_tab_on_emptied_field() {
    let (mut h, id) = open("filter.blur.gaussianBlur");
    let before = value(&h, id, "radius");
    focus_and_clear(&mut h, "Radius");
    h.key_press(egui::Key::Tab);
    h.run_steps(3);

    assert_eq!(alerts(&h), [], "other shared-form dialogs stay silent on Tab");
    assert_eq!(value(&h, id, "radius"), before);
}

#[test]
fn not_measured_cases_keep_existing_behaviour() {
    let (mut h, id) = open(PINCH);
    type_into(&mut h, "Amount", "-");
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(alerts(&h), [], "bare minus keeps today's silent behaviour");
    assert_eq!(value(&h, id, "amount"), Some(50.0));

    let (mut h, _) = open(PINCH);
    focus_and_clear(&mut h, "Amount");
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(alerts(&h), [], "Enter in an emptied field keeps today's silent behaviour");
}

#[test]
fn double_click_in_amount_does_not_reset_it() {
    let (mut h, id) = open(PINCH);
    set(&mut h, id, "amount", 25.0);
    h.get_by_role_and_label(Role::SpinButton, "Amount").click();
    h.get_by_role_and_label(Role::SpinButton, "Amount").click();
    h.run_steps(3);
    assert_eq!(value(&h, id, "amount"), Some(25.0));
}

#[test]
fn scripted_fraction_is_kept_as_set() {
    let (mut h, id) = open(PINCH);
    set(&mut h, id, "amount", 12.5);
    h.run_steps(2);
    assert_eq!(value(&h, id, "amount"), Some(12.5));
}

#[test]
fn confirming_a_smart_filter_edit_leaves_the_menu_dialogs_amount() {
    let (mut h, id) = open(PINCH);
    h.state_mut().run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    set(&mut h, id, "amount", 20.0);
    h.get_by_label("OK").click();
    h.run_steps(6);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "the menu dialog closed");

    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    let target = crate::smart_filter_dialog::target(h.state(), layer, 0).expect("Pinch is a smart filter");
    let recorded = json!({"amount": 20});
    let edit = crate::filter_dialog::open_smart_edit(h.state_mut(), PINCH, recorded.as_object().unwrap(), target).unwrap();
    h.run_steps(4);
    set(&mut h, edit, "amount", -80.0);
    h.get_by_label("OK").click();
    h.run_steps(6);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(edit).is_none(), "the smart filter edit closed");
    let stored = crate::smart_filter_dialog::target(h.state(), layer, 0).unwrap();
    assert_eq!(stored["filter"]["params"]["amount"], json!(-80.0), "the smart filter took the edit: {stored}");

    let reopened = crate::filter_dialog::open(h.state_mut(), PINCH).unwrap();
    h.run_steps(4);
    assert_eq!(value(&h, reopened, "amount"), Some(20.0), "the menu dialog keeps the Amount last confirmed from the menu");
}
