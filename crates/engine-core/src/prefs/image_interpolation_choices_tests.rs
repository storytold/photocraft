//! #25919: General › Image Interpolation offers the reference application's six methods. Preserve Details belongs to
//! Image Size only: the preference refuses it, and a settings file that still holds it loads as Bicubic Automatic.

use serde_json::json;

use super::saved::{SavedPrefs, parse_prefs_json};
use super::{General, Interpolation, choices};

const PATH: &str = "general.imageInterpolation";

#[test]
fn the_six_methods_are_listed_in_the_reference_order_and_can_be_set() {
    let listed = choices(PATH).unwrap();
    assert_eq!(listed, ["nearestNeighbor", "bilinear", "bicubic", "bicubicSmoother", "bicubicSharper", "bicubicAutomatic"]);
    let mut s = crate::session();
    assert_eq!(s.execute("prefs.get", json!({"path": PATH})).unwrap(), json!("bicubicAutomatic"), "the default");
    for id in listed {
        s.execute("prefs.set", json!({"path": PATH, "value": id})).unwrap();
        assert_eq!(s.execute("prefs.get", json!({"path": PATH})).unwrap(), json!(id));
    }
}

#[test]
fn preserve_details_is_refused_alone_in_a_batch_and_in_the_section() {
    let mut s = crate::session();
    s.execute("prefs.set", json!({"path": PATH, "value": "bilinear"})).unwrap();
    let mut section = s.execute("prefs.get", json!({"path": "general"})).unwrap();
    section["imageInterpolation"] = json!("preserveDetails");
    for params in
        [json!({"path": PATH, "value": "preserveDetails"}), json!({"values": {PATH: "preserveDetails"}}), json!({"path": "general", "value": section})]
    {
        let error = s.execute("prefs.set", params.clone()).unwrap_err().to_string();
        assert!(error.contains(PATH) && error.contains("preserveDetails"), "{params}: {error}");
        assert_eq!(s.prefs().general.image_interpolation, Interpolation::Bilinear, "{params}: the stored method stays");
    }
    // The section as a list of its values, inside the whole preferences, names no method to check: refused as a whole.
    let params = json!({"path": "", "value": {"general": ["adobe", "preserveDetails"]}});
    let error = s.execute("prefs.set", params).unwrap_err().to_string();
    assert!(error.contains("`general` needs an object"), "{error}");
    assert_eq!(s.prefs().general.image_interpolation, Interpolation::Bilinear);
}

#[test]
fn a_stored_preserve_details_loads_as_bicubic_automatic() {
    let text = json!({"version": 3, "general": {"imageInterpolation": "preserveDetails", "beepWhenDone": true}}).to_string();
    let (saved, invalid) = parse_prefs_json(&text).unwrap();
    assert_eq!(saved.prefs.general.image_interpolation, Interpolation::BicubicAutomatic);
    assert!(saved.prefs.general.beep_when_done, "the section's other values load");
    assert!(invalid.is_empty(), "an earlier version's own value is not reported as damaged");

    // The settings store reads a whole section strictly, so the old value must not cost the section's other values.
    let saved: SavedPrefs = serde_json::from_str(&text).unwrap();
    assert_eq!(saved.prefs.general, General { beep_when_done: true, ..General::default() });
}

#[test]
fn every_other_stored_method_loads_as_itself_and_an_unknown_one_is_reported() {
    for id in Interpolation::NAMES {
        let (saved, invalid) = parse_prefs_json(&json!({"version": 3, "general": {"imageInterpolation": id}}).to_string()).unwrap();
        assert_eq!(saved.prefs.general.image_interpolation.name(), *id);
        assert!(invalid.is_empty(), "{id}");
    }
    let (saved, invalid) = parse_prefs_json(&json!({"version": 3, "general": {"imageInterpolation": "sinc"}}).to_string()).unwrap();
    assert_eq!(saved.prefs.general.image_interpolation, Interpolation::default());
    assert_eq!(invalid.len(), 1);
}
