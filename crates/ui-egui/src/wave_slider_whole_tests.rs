//! Wave's preview and OK use the whole numbers shown in the dialog (#32448).

use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue};
use serde_json::json;

use crate::dialogs::filter_dialog::command_params;

#[test]
fn remembered_wave_fractions_run_as_the_displayed_values() {
    let fields = DialogFields::from_pairs([
        ("generators", FieldValue::Number(31.307)),
        ("wavelengthMin", FieldValue::Number(10.75)),
        ("wavelengthMax", FieldValue::Number(499.123)),
        ("amplitudeMin", FieldValue::Number(5.5)),
        ("amplitudeMax", FieldValue::Number(20.5)),
        ("seed", FieldValue::Int(7)),
    ]);
    let sent = command_params("filter.distort.wave", &fields);
    assert_eq!(sent["generators"], json!(31.0));
    assert_eq!(sent["wavelengthMin"], json!(11.0));
    assert_eq!(sent["wavelengthMax"], json!(499.0));
    assert_eq!(sent["amplitudeMin"], json!(6.0));
    assert_eq!(sent["amplitudeMax"], json!(20.0));
    assert_eq!(sent["seed"], json!(7));
}
