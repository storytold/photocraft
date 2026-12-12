//! Data point sets saved by name (#16524): save, list, apply by name, delete, and keep them with
//! the preferences.

use super::*;
use crate::prefs::SavedPrefsExt;

const POINTS: &str = "image.analysis.selectDataPoints";
const LIST: &str = "image.analysis.dataPointPresets";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 4, "height": 4})).unwrap();
    s
}

fn audit(s: &mut Session) -> Value {
    s.execute(POINTS, json!({"selection": ["label", "document", "area"], "ruler": ["length"], "count": ["count"]})).unwrap();
    s.execute(POINTS, json!({"preset": "Area audit", "save": true})).unwrap()
}

fn recorded_keys(s: &mut Session) -> Vec<String> {
    let r = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    r["rows"][0]["values"].as_object().unwrap().keys().cloned().collect()
}

#[test]
fn a_saved_set_comes_back_by_name_after_a_reset_with_all_three_lists() {
    let mut s = session();
    let saved = audit(&mut s);
    let reset = s.execute(POINTS, json!({"reset": true})).unwrap();
    assert_ne!(reset["selected"], saved["selected"]);

    let applied = s.execute(POINTS, json!({"preset": "Area audit"})).unwrap();
    assert_eq!(applied["selected"], saved["selected"]);
    assert_eq!(applied["dataPoints"], saved["dataPoints"]);
    assert!(applied["dataPoints"]["ruler"].as_array().unwrap().contains(&json!("length")));

    let keys = recorded_keys(&mut s);
    for key in ["label", "document", "area"] {
        assert!(keys.iter().any(|k| k == key), "{key} in {keys:?}");
    }
    assert!(!keys.iter().any(|k| k == "histogram"), "{keys:?}");
}

#[test]
fn saving_names_the_current_set_and_lists_it() {
    let mut s = session();
    assert!(s.execute(LIST, json!({})).unwrap()["presets"].as_array().unwrap().is_empty());
    let saved = audit(&mut s);
    // The set in use is unchanged by saving it.
    assert_eq!(s.execute(POINTS, json!({})).unwrap()["selected"], saved["selected"]);
    let list = s.execute(LIST, json!({})).unwrap();
    assert_eq!(list["presets"][0]["name"], "Area audit");
    assert_eq!(list["presets"][0]["selected"], saved["selected"]);
}

#[test]
fn an_unknown_name_is_refused_and_keeps_the_current_set() {
    let mut s = session();
    audit(&mut s);
    let before = s.execute(POINTS, json!({})).unwrap();
    let err = s.execute(POINTS, json!({"preset": "No such set"})).unwrap_err();
    assert!(err.to_string().contains("No such set"), "{err}");
    assert_eq!(s.execute(POINTS, json!({})).unwrap(), before);
}

#[test]
fn lists_in_the_same_call_adjust_the_loaded_set() {
    let mut s = session();
    audit(&mut s);
    s.execute(POINTS, json!({"reset": true})).unwrap();
    let r = s.execute(POINTS, json!({"preset": "Area audit", "selection": {"perimeter": true}})).unwrap();
    assert!(r["selected"].as_array().unwrap().contains(&json!("perimeter")));
    assert!(r["selected"].as_array().unwrap().contains(&json!("area")));
}

#[test]
fn bad_save_requests_are_errors_that_save_nothing() {
    let mut s = session();
    for p in [
        json!({"save": true}),
        json!({"preset": "", "save": true}),
        json!({"preset": "  ", "save": true}),
        json!({"preset": "x".repeat(500), "save": true}),
        json!({"preset": 7, "save": true}),
        json!({"preset": "Ok", "save": "yes"}),
        json!({"preset": "Ok", "save": true, "selection": ["nonsense"]}),
    ] {
        assert!(s.execute(POINTS, p.clone()).is_err(), "{p}");
    }
    assert!(s.execute(LIST, json!({})).unwrap()["presets"].as_array().unwrap().is_empty());
}

#[test]
fn delete_forgets_a_name_and_refuses_an_unknown_one() {
    let mut s = session();
    audit(&mut s);
    assert!(s.execute(LIST, json!({"delete": "Other"})).is_err());
    assert!(s.execute(LIST, json!({"delete": 1})).is_err());
    assert!(s.execute(LIST, json!({"delete": "Area audit"})).unwrap()["presets"].as_array().unwrap().is_empty());
    assert!(s.execute(POINTS, json!({"preset": "Area audit"})).is_err());
}

#[test]
fn saved_sets_come_back_from_the_saved_preferences() {
    let mut s = session();
    let saved = audit(&mut s);
    let text = s.prefs_to_json();

    let mut later = session();
    later.load_prefs_json(&text).unwrap();
    let applied = later.execute(POINTS, json!({"preset": "Area audit"})).unwrap();
    assert_eq!(applied["selected"], saved["selected"]);
}

#[test]
fn a_saved_key_this_build_does_not_know_is_dropped_and_an_empty_set_is_refused() {
    let mut s = session();
    s.edit_prefs(|p| {
        p.data_point_presets.insert("Old".into(), vec!["area".into(), "retired".into()]);
        p.data_point_presets.insert("Gone".into(), vec!["retired".into()]);
    });
    let r = s.execute(POINTS, json!({"preset": "Old"})).unwrap();
    assert_eq!(r["selected"], json!(["area"]));
    assert!(s.execute(POINTS, json!({"preset": "Gone"})).is_err());
    assert!(s.execute(POINTS, json!({"preset": "Gone", "selection": {"perimeter": true}})).is_err());
    assert_eq!(s.execute(POINTS, json!({})).unwrap()["selected"], json!(["area"]));
}

#[test]
fn dotted_preset_names_survive_root_prefs_roundtrip() {
    let mut s = session();
    let saved = s.execute(POINTS, json!({"preset": "Audit.v1", "save": true, "selection": ["area"]})).unwrap();
    let all = s.execute("prefs.get", json!({})).unwrap();

    let mut later = session();
    later.execute("prefs.set", json!({"path": "", "value": all})).unwrap();
    let applied = later.execute(POINTS, json!({"preset": "Audit.v1"})).unwrap();
    assert_eq!(applied["selected"], saved["selected"]);
}

/// `prefs.set` keeps the same 200-set limit as saving, for the field and for the whole store.
#[test]
fn preference_writes_cannot_store_more_sets_than_saving_allows() {
    let sets = |n: usize| Value::Object((0..n).map(|i| (format!("Set {i}"), json!(["area"]))).collect());
    let mut s = session();
    assert!(s.execute("prefs.set", json!({"path": "dataPointPresets", "value": sets(201)})).is_err());
    let mut all = s.execute("prefs.get", json!({})).unwrap();
    all["dataPointPresets"] = sets(201);
    assert!(s.execute("prefs.set", json!({"path": "", "value": all})).is_err());
    assert!(s.prefs().data_point_presets.is_empty(), "a refused write stores nothing");
    s.execute("prefs.set", json!({"path": "dataPointPresets", "value": sets(200)})).unwrap();
    assert_eq!(s.prefs().data_point_presets.len(), 200);
}
