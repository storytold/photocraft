//! Measurement scales saved by name (#16525): save, list, apply by name, delete, and keep them
//! with the preferences.

use super::*;
use crate::prefs::SavedPrefsExt;

const CMD: &str = "image.analysis.setMeasurementScale";
const LIST: &str = "image.analysis.measurementScalePresets";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    s
}

fn save_stage(s: &mut Session) {
    s.execute(CMD, json!({"preset": "Stage micrometer", "save": true, "pixelLength": 20, "logicalLength": 5, "units": "mm"})).unwrap();
}

fn selection_area(s: &mut Session) -> f64 {
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 16, "height": 16})).unwrap();
    let r = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    r["rows"][0]["values"]["area"].as_f64().unwrap()
}

#[test]
fn a_saved_scale_is_listed_and_applies_by_name_in_a_fresh_document() {
    let mut s = session();
    save_stage(&mut s);
    // Saving leaves the document's own scale alone.
    assert!(s.execute(CMD, json!({})).unwrap()["default"].as_bool().unwrap());

    let list = s.execute(LIST, json!({})).unwrap();
    assert_eq!(list["presets"][0]["name"], "Stage micrometer");

    s.execute("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    let applied = s.execute(CMD, json!({"preset": "Stage micrometer"})).unwrap();
    assert_eq!(applied["pixelLength"], 20.0);
    assert_eq!(applied["logicalLength"], 5.0);
    assert_eq!(applied["units"], "mm");
    assert!(applied["factor"].as_f64().unwrap() < 1.0);
}

#[test]
fn a_named_scale_changes_only_the_document_it_was_applied_to() {
    let mut s = session();
    save_stage(&mut s);
    let default_area = selection_area(&mut s);
    s.execute(CMD, json!({"preset": "Stage micrometer"})).unwrap();
    let scaled_area = selection_area(&mut s);
    assert!(scaled_area < default_area, "{scaled_area} vs {default_area}");

    s.execute("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    assert_eq!(selection_area(&mut s), default_area);
}

#[test]
fn an_unknown_name_is_refused_and_keeps_the_scale() {
    let mut s = session();
    s.execute(CMD, json!({"pixelLength": 10, "logicalLength": 1, "units": "cm"})).unwrap();
    let before = s.execute(CMD, json!({})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    let err = s.execute(CMD, json!({"preset": "Nothing saved"})).unwrap_err();
    assert!(err.to_string().contains("Nothing saved"), "{err}");
    assert_eq!(s.execute(CMD, json!({})).unwrap(), before);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

#[test]
fn applying_a_named_scale_is_one_history_step_and_a_repeat_adds_none() {
    let mut s = session();
    save_stage(&mut s);
    let steps = s.active().unwrap().history.past_len();
    s.execute(CMD, json!({"preset": "Stage micrometer"})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    s.execute(CMD, json!({"preset": "Stage micrometer"})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
}

#[test]
fn bad_save_requests_are_errors_that_save_nothing() {
    let mut s = session();
    for p in [
        json!({"preset": "", "save": true}),
        json!({"preset": "   ", "save": true}),
        json!({"preset": "Default", "save": true}),
        json!({"preset": "custom", "save": true}),
        json!({"preset": "x".repeat(500), "save": true}),
        json!({"preset": "Bad", "save": true, "pixelLength": -1}),
        json!({"preset": "Bad", "save": true, "units": " "}),
    ] {
        assert!(s.execute(CMD, p.clone()).is_err(), "{p}");
    }
    assert!(s.execute(LIST, json!({})).unwrap()["presets"].as_array().unwrap().is_empty());
}

#[test]
fn saving_again_under_a_name_replaces_it() {
    let mut s = session();
    save_stage(&mut s);
    s.execute(CMD, json!({"preset": "Stage micrometer", "save": true, "pixelLength": 40, "logicalLength": 5, "units": "mm"})).unwrap();
    let list = s.execute(LIST, json!({})).unwrap();
    assert_eq!(list["presets"].as_array().unwrap().len(), 1);
    assert_eq!(list["presets"][0]["pixelLength"], 40.0);
}

#[test]
fn delete_forgets_a_name_and_refuses_an_unknown_one() {
    let mut s = session();
    save_stage(&mut s);
    assert!(s.execute(LIST, json!({"delete": "Other"})).is_err());
    assert!(s.execute(LIST, json!({"delete": 3})).is_err());
    let list = s.execute(LIST, json!({"delete": "Stage micrometer"})).unwrap();
    assert!(list["presets"].as_array().unwrap().is_empty());
    assert!(s.execute(CMD, json!({"preset": "Stage micrometer"})).is_err());
}

#[test]
fn saved_scales_come_back_from_the_saved_preferences() {
    let mut s = session();
    save_stage(&mut s);
    let saved = s.prefs_to_json();

    let mut later = session();
    assert!(later.execute(LIST, json!({})).unwrap()["presets"].as_array().unwrap().is_empty());
    later.load_prefs_json(&saved).unwrap();
    let applied = later.execute(CMD, json!({"preset": "Stage micrometer"})).unwrap();
    assert_eq!(applied["units"], "mm");
}

#[test]
fn applying_a_name_with_stray_spaces_finds_the_saved_scale() {
    let mut s = session();
    s.execute(CMD, json!({"preset": "  Stage micrometer ", "save": true, "pixelLength": 20, "logicalLength": 5, "units": "mm"})).unwrap();
    let applied = s.execute(CMD, json!({"preset": " Stage micrometer  "})).unwrap();
    assert_eq!(applied["units"], "mm");
    assert!(s.execute(LIST, json!({"delete": "Stage micrometer "})).is_ok());
}

#[test]
fn a_bad_scale_written_through_the_preferences_is_not_applied() {
    let mut s = session();
    save_stage(&mut s);
    // Break the saved logical length behind the command's back, as `prefs.set` or a hand-edited file could.
    let mut prefs: Value = serde_json::from_str(&s.prefs_to_json()).unwrap();
    prefs["measurementScales"]["Stage micrometer"]["logical_length"] = json!(-5.0);
    let prefs = prefs.to_string();
    let mut later = session();
    later.load_prefs_json(&prefs).unwrap();
    let before = later.execute(CMD, json!({})).unwrap();
    assert!(later.execute(CMD, json!({"preset": "Stage micrometer"})).is_err());
    assert_eq!(later.execute(CMD, json!({})).unwrap(), before);
}

#[test]
fn the_preferences_refuse_a_scale_the_command_would_refuse() {
    let mut s = session();
    save_stage(&mut s);
    let bad = [
        json!({"Bad": {"pixel_length": 1, "logical_length": -1, "units": "mm"}}),
        json!({"Bad": {"pixel_length": 0, "logical_length": 1, "units": "mm"}}),
        json!({"Bad": {"pixel_length": 1, "logical_length": 1, "units": " "}}),
        json!({"default": {"pixel_length": 1, "logical_length": 1, "units": "mm"}}),
        json!({" padded": {"pixel_length": 1, "logical_length": 1, "units": "mm"}}),
    ];
    for map in bad {
        assert!(s.execute("prefs.set", json!({"path": "measurementScales", "value": map.clone()})).is_err(), "{map}");
    }
    let list = s.execute(LIST, json!({})).unwrap();
    assert_eq!(list["presets"].as_array().unwrap().len(), 1, "a refused write changes nothing");
    s.execute("prefs.set", json!({"path": "measurementScales", "value": {"Ok": {"pixel_length": 2, "logical_length": 3, "units": "mm"}}})).unwrap();
    assert_eq!(s.execute(CMD, json!({"preset": "Ok"})).unwrap()["units"], "mm");
}
