//! #31806: Leaving Ripple's Amount field empty shows a `"Ripple"` alert naming `-999` and `999`
//! without a unit before restoring the previous value.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::{PhotocraftApp, Services, filter_dialog};

const RIPPLE: &str = "filter.distort.ripple";
const PINCH: &str = "filter.distort.pinch";

type App = Harness<'static, Box<PhotocraftApp>>;

fn open(command: &str, smart: bool) -> (App, DialogId, usize) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let steps = app.session.active().unwrap().history.entries().len();
    let id = if smart {
        filter_dialog::open_smart_edit(&mut app, command, &Map::new(), Value::Null).unwrap()
    } else {
        filter_dialog::open(&mut app, command).unwrap()
    };
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, id, steps)
}

fn clear_amount(h: &mut App) {
    h.get_by_role_and_label(Role::SpinButton, "Amount").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    h.run_steps(1);
}

fn alerts(h: &App) -> Vec<(String, String)> {
    let dialogs = h.state().framework.dialogs.open_dialogs();
    let messages = dialogs.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned));
    h.query_all_by_role(Role::AlertDialog).map(|n| n.accesskit_node().label().unwrap_or_default()).zip(messages).collect()
}

fn amount_value(h: &App, id: DialogId) -> Option<f64> {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("dialog stays open").fields().number("amount")
}

#[test]
fn ripple_clearing_amount_and_pressing_tab_alerts_and_restores_previous_value() {
    for smart in [false, true] {
        let (mut h, id, steps) = open(RIPPLE, smart);
        let ctx = h.ctx.clone();
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "amount", json!(42)).unwrap();
        h.run_steps(2);

        clear_amount(&mut h);
        h.key_press(Key::Tab);
        h.run_steps(4);

        let shown = alerts(&h);
        assert_eq!(shown.len(), 1, "smart={smart}: expected one alert, got {shown:?}");
        assert_eq!(shown[0].0, "Ripple", "smart={smart}: alert title");
        let message = &shown[0].1;
        assert!(message.contains("A value between -999 and 999 is required"), "smart={smart}: expected plain-limit value wording, got {message:?}");
        assert!(!message.contains('%'), "smart={smart}: limits must not include a unit: {message:?}");
        assert!(!message.contains("Closest value inserted"), "smart={smart}: the empty-field alert must not use the range wording: {message:?}");

        assert_eq!(amount_value(&h, id), Some(42.0), "smart={smart}: previous value restored");
        assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Amount").accesskit_node().numeric_value(), Some(42.0));
        assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "smart={smart}: nothing applied");
    }
}

#[test]
fn ripple_clicking_ok_over_emptied_amount_alerts_without_applying() {
    let (mut h, id, steps) = open(RIPPLE, false);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "amount", json!(-35)).unwrap();
    h.run_steps(2);

    clear_amount(&mut h);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);

    let shown = alerts(&h);
    assert_eq!(shown.len(), 1, "expected one alert on OK over emptied field: {shown:?}");
    assert_eq!(shown[0].0, "Ripple");
    assert!(shown[0].1.contains("A value between -999 and 999 is required") && !shown[0].1.contains('%'));
    assert!(!shown[0].1.contains("Closest value inserted"), "the empty-field alert must not use the range wording: {:?}", shown[0].1);
    assert_eq!(amount_value(&h, id), Some(-35.0));
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "nothing applied");
}

#[test]
fn ripple_clicking_cancel_over_emptied_amount_leaves_no_phantom_alert_on_reopen() {
    let (mut h, _, steps) = open(RIPPLE, false);

    clear_amount(&mut h);
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);

    assert!(alerts(&h).is_empty(), "Cancel must not leave an alert open");
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps);

    filter_dialog::open(h.state_mut(), RIPPLE).unwrap();
    h.run_steps(4);
    assert!(alerts(&h).is_empty(), "reopening Ripple must not show a stale alert");
}

#[test]
fn ripple_out_of_range_amount_still_clamps_with_range_alert() {
    for (typed, limit) in [("1500", 999.0), ("-1500", -999.0)] {
        let (mut h, id, _) = open(RIPPLE, false);
        h.get_by_role_and_label(Role::SpinButton, "Amount").click();
        h.run_steps(1);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(egui::Event::Text(typed.into()));
        h.run_steps(1);
        h.key_press(Key::Tab);
        h.run_steps(4);

        let shown = alerts(&h);
        assert_eq!(shown, [("Ripple".to_owned(), "A value between -999 and 999 is required. Closest value inserted.".to_owned())]);
        assert_eq!(amount_value(&h, id), Some(limit));
    }
}

#[test]
fn ripple_recorded_fractional_amount_opens_whole_and_refusals_keep_shared_wording() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let values = Map::from_iter([("amount".to_owned(), json!(81.4))]);
    let id = filter_dialog::open_smart_edit(&mut app, RIPPLE, &values, Value::Null).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    assert_eq!(amount_value(&h, id), Some(81.0), "what the row shows is what OK applies");

    let ctx = h.ctx.clone();
    let refused = h.state_mut().framework.dialogs.set_json_field(&ctx, id, "amount", json!(1500)).unwrap_err();
    assert!(refused.contains("can't take"), "the shared refusal wording: {refused:?}");
}

#[test]
fn ripple_other_shared_form_dialogs_keep_silent_empty_restore_on_tab() {
    let (mut h, id, steps) = open(PINCH, false);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "amount", json!(25)).unwrap();
    h.run_steps(2);

    clear_amount(&mut h);
    h.key_press(Key::Tab);
    h.run_steps(4);

    assert!(alerts(&h).is_empty(), "Pinch must restore emptied Amount silently on Tab");
    assert_eq!(amount_value(&h, id), Some(25.0));
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps);
}

#[test]
fn ripple_empty_amount_alert_title_uses_translation_system() {
    let catalog: &'static str = "\tRipple\tKräuseln\n";
    crate::i18n::with_language(crate::i18n::fixture_lang("de", catalog), || {
        let (mut h, _, _) = open(RIPPLE, false);
        clear_amount(&mut h);
        h.key_press(Key::Tab);
        h.run_steps(4);

        let shown = alerts(&h);
        assert_eq!(shown.len(), 1, "expected one translated alert: {shown:?}");
        assert_eq!(shown[0].0, "Kräuseln", "alert title must go through the translation system");
    });
}
