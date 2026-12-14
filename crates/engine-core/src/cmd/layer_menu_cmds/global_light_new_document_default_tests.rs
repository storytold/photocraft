use photocraft_doc::GlobalLight;
use serde_json::{Value, json};

use crate::Session;
use crate::prefs::SavedPrefsExt;

fn active_global_light(s: &Session) -> GlobalLight {
    s.active().expect("active document").doc.global_light
}

#[test]
fn no_document_global_light_command_is_enabled() {
    let s = crate::session();
    assert!(s.active().is_none());
    assert!(s.is_enabled("layer.layerStyle.globalLight"), "layer.layerStyle.globalLight should be enabled without an open document");
    assert_eq!(s.disabled_reason("layer.layerStyle.globalLight"), None);
}

#[test]
fn no_document_global_light_sets_and_applies_new_document_default() {
    let mut s = crate::session();

    // Without a stored override, new documents start at 120 / 30.
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    assert_eq!(active_global_light(&s), GlobalLight { angle: 120.0, altitude: 30.0 });
    s.execute("file.close", json!({"save": "discard"})).unwrap();

    // Setting Global Light with no document open updates the stored default and adds no history state.
    let res = s.execute("layer.layerStyle.globalLight", json!({"angle": 75.0, "altitude": 20.0})).unwrap();
    assert_eq!(res["angle"].as_f64(), Some(75.0));
    assert_eq!(res["altitude"].as_f64(), Some(20.0));
    assert!(s.documents().is_empty(), "no document or history state should be created");

    // Partial updates preserve the other field from the stored default, with the same wrap/clamp rules.
    let res = s.execute("layer.layerStyle.globalLight", json!({"angle": 270.0})).unwrap();
    assert_eq!(res["angle"].as_f64(), Some(-90.0));
    assert_eq!(res["altitude"].as_f64(), Some(20.0));

    let res = s.execute("layer.layerStyle.globalLight", json!({"altitude": 150.0})).unwrap();
    assert_eq!(res["angle"].as_f64(), Some(-90.0));
    assert_eq!(res["altitude"].as_f64(), Some(90.0));

    let res = s.execute("layer.layerStyle.globalLight", json!({"altitude": -10.0})).unwrap();
    assert_eq!(res["altitude"].as_f64(), Some(0.0));

    // Invalid numbers return Err without mutating the stored default.
    assert!(s.execute("layer.layerStyle.globalLight", json!({"angle": 1e39_f64})).is_err());
    assert!(s.execute("layer.layerStyle.globalLight", json!({"altitude": 1e39_f64})).is_err());
    let preserved = s.execute("layer.layerStyle.globalLight", json!({})).unwrap();
    assert_eq!(preserved["angle"].as_f64(), Some(-90.0));
    assert_eq!(preserved["altitude"].as_f64(), Some(0.0));

    // Set 75 / 20 and verify new documents across transparent/background/artboard start with it.
    s.execute("layer.layerStyle.globalLight", json!({"angle": 75.0, "altitude": 20.0})).unwrap();
    for params in
        [json!({"width": 32, "height": 32}), json!({"width": 32, "height": 32, "background": "white"}), json!({"width": 32, "height": 32, "artboard": true})]
    {
        s.execute("file.new", params).unwrap();
        assert_eq!(active_global_light(&s), GlobalLight { angle: 75.0, altitude: 20.0 });
        s.execute("file.close", json!({"save": "discard"})).unwrap();
    }
}

#[test]
fn open_document_global_light_stays_independent_of_new_document_default() {
    let mut s = crate::session();
    s.execute("layer.layerStyle.globalLight", json!({"angle": 75.0, "altitude": 20.0})).unwrap();

    // Open two documents (both start from the default 75 / 20) and change each independently.
    s.execute("file.new", json!({"width": 32, "height": 32, "name": "Doc A"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerStyle.globalLight", json!({"angle": 0.0, "altitude": 15.0})).unwrap();
    assert_eq!(active_global_light(&s), GlobalLight { angle: 0.0, altitude: 15.0 });

    s.execute("file.new", json!({"width": 32, "height": 32, "name": "Doc B"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerStyle.globalLight", json!({"angle": 52.0, "altitude": 40.0})).unwrap();
    assert_eq!(active_global_light(&s), GlobalLight { angle: 52.0, altitude: 40.0 });

    // Both existing documents kept their own Global Light independently.
    assert_eq!(s.documents()[0].doc.global_light, GlobalLight { angle: 0.0, altitude: 15.0 });
    assert_eq!(s.documents()[1].doc.global_light, GlobalLight { angle: 52.0, altitude: 40.0 });

    // Changing Global Light on an open document did not alter the stored default for new documents.
    s.execute("file.new", json!({"width": 32, "height": 32, "name": "Doc C"})).unwrap();
    assert_eq!(active_global_light(&s), GlobalLight { angle: 75.0, altitude: 20.0 });
}

#[test]
fn preferences_round_trip_and_missing_field_keeps_120_30() {
    let mut s = crate::session();
    s.execute("layer.layerStyle.globalLight", json!({"angle": 75.0, "altitude": 20.0})).unwrap();
    let saved = s.prefs_to_json();
    let parsed: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(parsed["globalLight"]["angle"].as_f64(), Some(75.0));
    assert_eq!(parsed["globalLight"]["altitude"].as_f64(), Some(20.0));

    let mut restored = crate::session();
    restored.load_prefs_json(&saved).unwrap();
    restored.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    assert_eq!(active_global_light(&restored), GlobalLight { angle: 75.0, altitude: 20.0 });

    let mut empty = crate::session();
    empty.load_prefs_json("{}").unwrap();
    empty.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    assert_eq!(active_global_light(&empty), GlobalLight { angle: 120.0, altitude: 30.0 });
}

#[test]
fn opened_files_keep_saved_global_light_regardless_of_default() {
    let dir = std::env::temp_dir().join(format!("photocraft-global-light-default-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pcraft = dir.join("saved.pcraft");
    let psd = dir.join("saved.psd");

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerStyle.globalLight", json!({"angle": 60.0, "altitude": 45.0})).unwrap();
    s.execute("file.saveACopy", json!({"path": pcraft.to_str().unwrap()})).unwrap();
    s.execute("file.saveACopy", json!({"path": psd.to_str().unwrap()})).unwrap();
    s.execute("file.close", json!({"save": "discard"})).unwrap();

    // Change the new-document default to something else before reopening the saved files.
    s.execute("layer.layerStyle.globalLight", json!({"angle": 75.0, "altitude": 20.0})).unwrap();

    for path in [&pcraft, &psd] {
        s.execute("file.openAs", json!({"path": path.to_str().unwrap()})).unwrap();
        assert_eq!(active_global_light(&s), GlobalLight { angle: 60.0, altitude: 45.0 }, "path {path:?} should keep saved Global Light");
        s.execute("file.close", json!({"save": "discard"})).unwrap();
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn prefs_set_validates_global_light_bounds_and_keeps_valid_values() {
    let mut s = crate::session();

    // Valid values including boundary values and partial updates are accepted and kept unchanged.
    s.execute("prefs.set", json!({"path": "globalLight", "value": {"angle": 75, "altitude": 20}})).unwrap();
    assert_eq!(s.prefs().global_light, GlobalLight { angle: 75.0, altitude: 20.0 });

    for (angle, altitude) in [(-180.0, 0.0), (180.0, 90.0), (75.0, 20.0)] {
        s.execute("prefs.set", json!({"path": "globalLight", "value": {"angle": angle, "altitude": altitude}})).unwrap();
        assert_eq!(s.prefs().global_light, GlobalLight { angle, altitude });
    }

    s.execute("prefs.set", json!({"path": "globalLight", "value": {"angle": -45}})).unwrap();
    assert_eq!(s.prefs().global_light, GlobalLight { angle: -45.0, altitude: 20.0 });

    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    assert_eq!(active_global_light(&s), GlobalLight { angle: -45.0, altitude: 20.0 });
    s.execute("file.close", json!({"save": "discard"})).unwrap();

    // Out-of-range, non-finite, and unknown-key writes are rejected without mutating stored preferences.
    for params in [
        json!({"path": "globalLight", "value": {"angle": 75, "altitude": 150}}),
        json!({"path": "globalLight", "value": {"angle": 75, "altitude": -1}}),
        json!({"path": "globalLight", "value": {"angle": 270, "altitude": 20}}),
        json!({"path": "globalLight", "value": {"angle": -181, "altitude": 20}}),
        json!({"path": "globalLight", "value": {"angle": 1e39, "altitude": 20}}),
        json!({"path": "globalLight", "value": {"angle": 75, "altitude": 20, "extra": 1}}),
        json!({"path": "globalLight.altitude", "value": 150}),
        json!({"path": "globalLight.angle", "value": 1e39}),
        json!({"path": "", "value": {"globalLight": {"angle": 75, "altitude": 150}}}),
        json!({"values": {"globalLight.angle": 75, "globalLight.altitude": 150}}),
    ] {
        assert!(s.execute("prefs.set", params.clone()).is_err(), "{params}");
        assert_eq!(s.prefs().global_light, GlobalLight { angle: -45.0, altitude: 20.0 }, "{params}");
    }

    let mut prefs = s.prefs().clone();
    assert!(prefs.set("globalLight", json!({"angle": 75, "altitude": 150})).is_err());
    assert_eq!(prefs.global_light, GlobalLight { angle: -45.0, altitude: 20.0 });

    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    assert_eq!(active_global_light(&s), GlobalLight { angle: -45.0, altitude: 20.0 });
}

#[test]
fn loaded_and_direct_global_light_preferences_normalize_before_new_document() {
    // Loaded settings clamp/wrap out-of-range finite values and keep valid ones unchanged.
    let mut valid = crate::session();
    assert!(valid.load_prefs_json(r#"{"globalLight":{"angle":75,"altitude":20}}"#).unwrap().is_empty());
    valid.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    assert_eq!(active_global_light(&valid), GlobalLight { angle: 75.0, altitude: 20.0 });

    let mut high = crate::session();
    assert!(high.load_prefs_json(r#"{"globalLight":{"angle":75,"altitude":150}}"#).unwrap().is_empty());
    assert_eq!(high.prefs().global_light, GlobalLight { angle: 75.0, altitude: 90.0 });
    high.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    assert_eq!(active_global_light(&high), GlobalLight { angle: 75.0, altitude: 90.0 });

    let mut wrapped = crate::session();
    assert!(wrapped.load_prefs_json(r#"{"globalLight":{"angle":270,"altitude":-10}}"#).unwrap().is_empty());
    assert_eq!(wrapped.prefs().global_light, GlobalLight { angle: -90.0, altitude: 0.0 });
    wrapped.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    assert_eq!(active_global_light(&wrapped), GlobalLight { angle: -90.0, altitude: 0.0 });

    // Non-finite numbers reset only the offending field to its default while preserving valid siblings.
    let mut non_finite = crate::session();
    let invalid = non_finite.load_prefs_json(r#"{"globalLight":{"angle":1e39,"altitude":20}}"#).unwrap();
    assert_eq!(invalid.iter().map(crate::prefs::InvalidPref::path).collect::<Vec<_>>(), ["globalLight.angle"]);
    assert_eq!(non_finite.prefs().global_light, GlobalLight { angle: 120.0, altitude: 20.0 });

    // Direct SavedPrefs loading (e.g. from TOML) normalizes non-finite and out-of-bounds fields.
    let mut saved = non_finite.saved_prefs();
    saved.prefs.global_light = GlobalLight { angle: f32::NAN, altitude: 150.0 };
    assert!(non_finite.set_saved_prefs(saved).is_empty());
    assert_eq!(non_finite.prefs().global_light, GlobalLight { angle: 120.0, altitude: 90.0 });

    // Direct in-memory preference edits are still normalized before entering a new document.
    let mut direct = crate::session();
    direct.edit_prefs(|p| p.global_light = GlobalLight { angle: 270.0, altitude: 150.0 });
    direct.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    assert_eq!(active_global_light(&direct), GlobalLight { angle: -90.0, altitude: 90.0 });
}
