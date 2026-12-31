use serde_json::json;

use super::SavedPrefsExt;

const PATH: &str = "fileHandling.maximizePsdCompatibility";

#[test]
fn maximize_psd_compatibility_defaults_to_ask() {
    let mut s = crate::session();
    assert_eq!(s.execute("prefs.get", json!({"path": PATH})).unwrap(), "ask");
}

#[test]
fn saved_maximize_psd_compatibility_choices_load_unchanged() {
    for choice in ["always", "never", "ask"] {
        let mut s = crate::session();
        let saved = json!({"fileHandling": {"maximizePsdCompatibility": choice}}).to_string();
        assert!(s.load_prefs_json(&saved).unwrap().is_empty(), "{choice}");
        assert_eq!(s.execute("prefs.get", json!({"path": PATH})).unwrap(), choice);
    }
}

#[test]
fn fresh_settings_still_save_the_psd_merged_image() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200, "depth": 16})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    for ext in ["psd", "psb"] {
        let out = dir.path().join(format!("fresh.{ext}"));
        s.execute("file.saveACopy", json!({"path": out})).unwrap();
        let psd = craft_psd::PsdFile::from_bytes(&std::fs::read(&out).unwrap()).unwrap();
        assert_eq!(psd.has_real_merged_data(), Some(true), "{ext}");
    }
}
