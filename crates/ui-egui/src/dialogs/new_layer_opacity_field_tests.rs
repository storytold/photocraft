//! #17372: New Layer Opacity takes whole percents; "50%" and an empty field parse as measured.

use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue};
use serde_json::json;

use super::params;

#[test]
fn typed_fractions_round_to_whole_percents() {
    let mut f = DialogFields::new();
    f.set("opacity", 33.6);
    assert_eq!(params(&f)["opacity"], json!(0.34));
    f.set("opacity", 33.4);
    assert_eq!(params(&f)["opacity"], json!(0.33));
}

#[test]
fn empty_opacity_is_zero_percent() {
    let mut f = DialogFields::new();
    // A cleared spin button keeps the key as empty text (`number` is `None`).
    f.set("opacity", FieldValue::Text(String::new()));
    assert!(f.contains("opacity"));
    assert_eq!(f.number("opacity"), None);
    assert_eq!(params(&f)["opacity"], json!(0.0));
}

#[test]
fn out_of_range_opacity_clamps_and_missing_defaults_to_full() {
    let mut f = DialogFields::new();
    f.set("opacity", 150.0);
    assert_eq!(params(&f)["opacity"], json!(1.0));
    f.set("opacity", -5.0);
    assert_eq!(params(&f)["opacity"], json!(0.0));
    let bare = DialogFields::new();
    assert_eq!(params(&bare)["opacity"], json!(1.0), "an unset field keeps the dialog's 100 % default");
}
