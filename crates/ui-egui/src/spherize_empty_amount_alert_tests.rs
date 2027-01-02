//! Leaving Spherize's Amount field empty alerts with plain limits before restoring the previous value (#32051).

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::{PhotocraftApp, Services, filter_dialog};

const SPHERIZE: &str = "filter.distort.spherize";
const GAUSSIAN_BLUR: &str = "filter.blur.gaussianBlur";
const INVALID_MESSAGE: &str = "Invalid numeric entry. A value between -100 and 100 is required. Previous value inserted.";
const RANGE_MESSAGE: &str = "A value between -100 and 100 is required. Closest value inserted.";

fn open_dialog(command: &str, smart_recorded: Option<Map<String, Value>>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    match smart_recorded {
        Some(recorded) => filter_dialog::open_smart_edit(&mut app, command, &recorded, Value::Null).unwrap(),
        None => filter_dialog::open(&mut app, command).unwrap(),
    };
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn clear_spin_button(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.key_press(egui::Key::Backspace);
    h.run_steps(1);
}

fn alert_messages(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<String> {
    h.state()
        .framework
        .dialogs
        .open_dialogs()
        .iter()
        .filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned))
        .collect()
}

fn spherize_runs(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    h.state().session.journal.iter().filter(|(id, _)| id == SPHERIZE).count()
}

#[test]
fn tab_from_emptied_amount_alerts_and_restores_previous_value() {
    let mut recorded = Map::new();
    recorded.insert("amount".into(), json!(42));
    for (smart, expected) in [(None, 100.0), (Some(recorded), 42.0)] {
        let mut h = open_dialog(SPHERIZE, smart);
        clear_spin_button(&mut h, "Amount");
        h.key_press(egui::Key::Tab);
        h.run_steps(4);

        h.get_by_role_and_label(Role::AlertDialog, "Spherize");
        assert_eq!(alert_messages(&h), [INVALID_MESSAGE]);
        let field = h.get_by_role_and_label(Role::SpinButton, "Amount");
        assert_eq!(field.accesskit_node().numeric_value(), Some(expected));
        assert!(field.accesskit_node().value().unwrap_or_default().contains('%'));
        assert_eq!(spherize_runs(&h), 0, "clearing Amount and pressing Tab must not apply Spherize");
    }
}

#[test]
fn ok_over_emptied_amount_alerts_without_applying() {
    let mut h = open_dialog(SPHERIZE, None);
    clear_spin_button(&mut h, "Amount");
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);

    h.get_by_role_and_label(Role::AlertDialog, "Spherize");
    assert_eq!(alert_messages(&h), [INVALID_MESSAGE]);
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Amount").accesskit_node().numeric_value(), Some(100.0));
    assert_eq!(spherize_runs(&h), 0, "clicking OK over an emptied Amount must not apply Spherize");
}

#[test]
fn cancel_over_emptied_amount_closes_cleanly_without_phantom_alert() {
    let mut h = open_dialog(SPHERIZE, None);
    clear_spin_button(&mut h, "Amount");
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);

    assert!(alert_messages(&h).is_empty(), "Cancel over emptied Amount must not open an alert");
    assert!(h.state().framework.dialogs.open_dialogs().is_empty(), "Spherize should be closed after Cancel");

    // Reopening Spherize must not surface a stale alert from the cancelled dialog.
    filter_dialog::open(h.state_mut(), SPHERIZE).unwrap();
    h.run_steps(4);
    assert!(alert_messages(&h).is_empty(), "reopening Spherize after Cancel must not show a phantom alert");
}

#[test]
fn out_of_range_amount_still_clamps_with_range_alert() {
    let mut h = open_dialog(SPHERIZE, None);
    h.get_by_role_and_label(Role::SpinButton, "Amount").click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("150".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);

    h.get_by_role_and_label(Role::AlertDialog, "Spherize");
    assert_eq!(alert_messages(&h), [RANGE_MESSAGE]);
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Amount").accesskit_node().numeric_value(), Some(100.0));
}

#[test]
fn other_shared_form_dialog_stays_silent_on_tab_from_emptied_field() {
    let mut h = open_dialog(GAUSSIAN_BLUR, None);
    let before = h.get_by_role_and_label(Role::SpinButton, "Radius").accesskit_node().numeric_value();
    clear_spin_button(&mut h, "Radius");
    h.key_press(egui::Key::Tab);
    h.run_steps(4);

    assert!(alert_messages(&h).is_empty(), "other shared-form dialogs must keep silent Tab restore");
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Radius").accesskit_node().numeric_value(), before);
}

#[test]
fn minus_sign_and_enter_in_empty_field_stay_silent() {
    // Minus sign only + Tab keeps today's silent restore.
    let mut h = open_dialog(SPHERIZE, None);
    h.get_by_role_and_label(Role::SpinButton, "Amount").click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("-".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    assert!(alert_messages(&h).is_empty(), "bare '-' on Tab must keep silent restore");
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Amount").accesskit_node().numeric_value(), Some(100.0));

    // Enter in an emptied Amount field keeps today's silent behaviour.
    clear_spin_button(&mut h, "Amount");
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(alert_messages(&h).is_empty(), "Enter in an emptied Amount field must not open the Tab alert");
}
