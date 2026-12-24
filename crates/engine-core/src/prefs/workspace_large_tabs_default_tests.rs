//! #26016: Large Tabs is on with fresh settings, and a saved choice wins over that default.

use serde_json::json;

use super::SavedPrefsExt;

const PATH: &str = "workspace.largeTabs";

#[test]
fn large_tabs_is_on_with_fresh_settings_and_after_a_reset() {
    let mut s = crate::session();
    assert_eq!(s.execute("prefs.get", json!({"path": PATH})).unwrap(), true);
    s.execute("prefs.set", json!({"path": PATH, "value": false})).unwrap();
    s.execute("prefs.reset", json!({"path": PATH})).unwrap();
    assert_eq!(s.execute("prefs.get", json!({"path": PATH})).unwrap(), true);
}

#[test]
fn a_saved_large_tabs_choice_loads_unchanged() {
    for choice in [false, true] {
        let mut s = crate::session();
        let saved = json!({"workspace": {"largeTabs": choice}}).to_string();
        assert!(s.load_prefs_json(&saved).unwrap().is_empty(), "{choice}");
        assert_eq!(s.execute("prefs.get", json!({"path": PATH})).unwrap(), choice);
    }
}

#[test]
fn a_saved_workspace_section_without_large_tabs_takes_the_default() {
    let mut s = crate::session();
    let saved = json!({"workspace": {"enableNarrowOptionsBar": true}}).to_string();
    assert!(s.load_prefs_json(&saved).unwrap().is_empty());
    assert_eq!(s.execute("prefs.get", json!({"path": PATH})).unwrap(), true);
}
