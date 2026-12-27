use serde_json::json;

use crate::Session;

/// Saves the selection as a new channel under `typed` and returns the name it got.
fn save(s: &mut Session, typed: &str) -> String {
    let r = s.execute("select.saveSelection", json!({"name": typed})).unwrap();
    r["name"].as_str().unwrap().to_string()
}

#[test]
fn save_selection_replaces_a_typed_automatic_name_with_the_next_one() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    for expected in ["Alpha 1", "Alpha 2", "Alpha 3"] {
        assert_eq!(save(&mut s, ""), expected);
    }
    for (typed, expected) in [("Alpha 1", "Alpha 4"), ("Alpha 9", "Alpha 5"), ("Alpha 0", "Alpha 6")] {
        assert_eq!(save(&mut s, typed), expected, "typed {typed:?}");
    }
    // Only exactly "Alpha <number>" is automatic; leading zeros are not measured and stay as typed.
    for typed in ["Alpha", "alpha 1", "Alpha 1x", "Alpha  2", "Alpha 09", "Keep", "Keep"] {
        assert_eq!(save(&mut s, typed), typed);
    }
    // Saving into an existing channel renames it to what was typed, as before.
    let r = s.execute("select.saveSelection", json!({"channel": 0, "operation": "replace", "name": "Alpha 9"})).unwrap();
    assert_eq!(r["name"], "Alpha 9");
}
