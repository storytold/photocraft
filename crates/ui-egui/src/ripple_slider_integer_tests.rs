use craft::ui::patterns::form_dialogs::HostedParamDialog;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, ParamKind};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;

use crate::dialogs::filter_dialog::{command_params, params};

#[test]
fn ripple_keeps_its_linear_track_and_applies_the_displayed_amount() {
    let command = "filter.distort.ripple";
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let rows = params(&mut app, command, photocraft_engine::commands::find(command).unwrap().params);
    let row = rows.iter().find(|p| p.key == "amount").unwrap();
    let ParamKind::Range { min, max, scale, .. } = &row.kind else { panic!("missing slider") };
    assert!(scale.value_at(&(*min..=*max), 0.5).abs() < 1e-6);

    let fields = DialogFields::from_pairs([("amount", FieldValue::Number(-173.64))]);
    assert_eq!(command_params(command, &fields)["amount"], json!(-174.0));
}

#[test]
fn ripple_shows_a_whole_saved_amount_and_rounds_typed_halves_away_from_zero() {
    check_amount("filter.distort.ripple");
}

pub(crate) fn check_amount(command: &str) {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 60, "height": 40, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 800.0))
        .build_ui_state(|ui, app: &mut Box<crate::PhotocraftApp>| crate::dialogs::run(app, ui), app);
    crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    let key = SaveKey::named(crate::dialogs::params::memory_scope(command));
    let saved = DialogFields::from_pairs([("amount", FieldValue::Number(43.77))]);
    set_saved_value(&h.ctx, &key, Some(saved));
    let id = crate::filter_dialog::open(h.state_mut(), command).unwrap();
    h.run_steps(4);
    for (input, expected) in [(None, 44.0), (Some("-12.5"), -13.0), (Some("12.5"), 13.0), (Some("12.4"), 12.0)] {
        if let Some(text) = input {
            h.get_by_role_and_label(Role::SpinButton, "Amount").click();
            h.run_steps(1);
            h.key_press_modifiers(Modifiers::COMMAND, Key::A);
            h.event(Event::Text(text.into()));
            h.run_steps(1);
            h.key_press(Key::Tab);
            h.run_steps(4);
        }
        let shown = h.get_by_role_and_label(Role::SpinButton, "Amount").accesskit_node().value().unwrap();
        assert_eq!(shown.trim_end_matches('%').trim().replace('−', "-"), expected.to_string(), "{command}: {input:?}");
        let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
        assert_eq!(command_params(command, dialog.fields())["amount"], json!(expected), "{command}: {input:?}");
    }
}
