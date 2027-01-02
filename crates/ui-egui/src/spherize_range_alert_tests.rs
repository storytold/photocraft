//! Spherize gives plain limits in the alert and keeps the percentage in the field (#32052).

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::{PhotocraftApp, Services, filter_dialog};

const SPHERIZE: &str = "filter.distort.spherize";

fn edit_amount(smart: bool, text: &str) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    if smart {
        filter_dialog::open_smart_edit(&mut app, SPHERIZE, &Map::new(), Value::Null).unwrap();
    } else {
        filter_dialog::open(&mut app, SPHERIZE).unwrap();
    }
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let field = h.get_by_role_and_label(Role::SpinButton, "Amount");
    assert!(field.accesskit_node().value().unwrap_or_default().contains('%'));
    field.click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    h
}

fn open_amount(recorded: Option<Map<String, Value>>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    match recorded {
        Some(recorded) => filter_dialog::open_smart_edit(&mut app, SPHERIZE, &recorded, Value::Null).unwrap(),
        None => filter_dialog::open(&mut app, SPHERIZE).unwrap(),
    };
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn amount_sent(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<f64> {
    let dialog = h.state().framework.dialogs.get::<HostedParamDialog>().expect("the Spherize dialog is hosted");
    filter_dialog::command_params(SPHERIZE, dialog.fields())["amount"].as_f64()
}

#[test]
fn typed_amount_reaches_the_dialog_before_the_field_is_left() {
    let mut h = open_amount(None);
    assert_eq!(amount_sent(&h), Some(100.0));
    h.get_by_role_and_label(Role::SpinButton, "Amount").click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("40".into()));
    h.run_steps(2);
    assert_eq!(amount_sent(&h), Some(40.0), "a typed Amount applies without Tab, Enter or a click elsewhere");
}

#[test]
fn untouched_fractional_amount_is_sent_as_the_whole_percentage_shown() {
    for (recorded, shown) in [(42.6, 43.0), (-17.4, -17.0)] {
        let mut params = Map::new();
        params.insert("amount".into(), json!(recorded));
        let h = open_amount(Some(params));
        let field = h.get_by_role_and_label(Role::SpinButton, "Amount");
        assert_eq!(field.accesskit_node().numeric_value(), Some(shown));
        assert_eq!(amount_sent(&h), Some(shown), "OK without editing sends what the row shows for {recorded}");
    }
}

#[test]
fn spherize_names_the_filter_and_clamps_to_the_nearest_limit() {
    for (smart, text, limit) in [(false, "150", 100.0), (true, "-150", -100.0)] {
        let h = edit_amount(smart, text);
        h.get_by_role_and_label(Role::AlertDialog, "Spherize");
        let dialogs = h.state().framework.dialogs.open_dialogs();
        let messages: Vec<_> = dialogs.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str()).collect();
        assert_eq!(messages, ["A value between -100 and 100 is required. Closest value inserted."]);
        assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Amount").accesskit_node().numeric_value(), Some(limit));
    }
}
