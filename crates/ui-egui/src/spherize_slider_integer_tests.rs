use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, ParamKind};
use serde_json::json;

use crate::dialogs::filter_dialog::{command_params, params};

#[test]
fn spherize_shows_a_whole_saved_amount_and_rounds_typed_halves_away_from_zero() {
    crate::ripple_slider_integer_tests::check_amount("filter.distort.spherize");
}

#[test]
fn spherize_keeps_its_linear_track_and_applies_the_displayed_amount() {
    let command = "filter.distort.spherize";
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let rows = params(&mut app, command, photocraft_engine::commands::find(command).unwrap().params);
    let row = rows.iter().find(|p| p.key == "amount").unwrap();
    let ParamKind::Range { min, max, scale, .. } = &row.kind else { panic!("missing slider") };
    assert!(scale.value_at(&(*min..=*max), 0.5).abs() < 1e-6);

    let fields = DialogFields::from_pairs([("amount", FieldValue::Number(43.77))]);
    assert_eq!(command_params(command, &fields)["amount"], json!(44.0));
}
