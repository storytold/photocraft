//! Editing a Wave endpoint pulls a crossed partner along, without changing stored pairs on open (#32444).

use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, set_param_field};
use serde_json::json;

#[test]
fn only_crossing_an_endpoint_moves_its_partner() {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let command = "filter.distort.wave";
    let spec = photocraft_engine::commands::find(command).unwrap().params;
    let rows = crate::dialogs::filter_dialog::params(&mut app, command, spec);
    for (min, max) in [("wavelengthMin", "wavelengthMax"), ("amplitudeMin", "amplitudeMax")] {
        let mut fields = DialogFields::from_pairs([(min, FieldValue::Number(10.0)), (max, FieldValue::Number(50.0))]);
        set_param_field(&rows, &mut fields, min, json!(300)).unwrap();
        assert_eq!(fields.number(max), Some(301.0));
        set_param_field(&rows, &mut fields, max, json!(100)).unwrap();
        assert_eq!(fields.number(min), Some(99.0));
        set_param_field(&rows, &mut fields, min, json!(100)).unwrap();
        assert_eq!(fields.number(max), Some(100.0));
        set_param_field(&rows, &mut fields, max, json!(200)).unwrap();
        assert_eq!(fields.number(min), Some(100.0));
    }
}
