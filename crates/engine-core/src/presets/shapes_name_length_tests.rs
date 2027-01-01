//! #31963: a renamed shape stores the first 240 characters of its new name, as Define Custom Shape does.

use serde_json::{Value, json};

use super::{CUSTOM_GROUP, all_groups};
use crate::Session;
use crate::edit_menu_cmds::MAX_SHAPE_NAME;
use crate::presets::PresetsExt;

/// A document with a defined custom shape named "Tri".
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [90, 10], [50, 80]]}]}})).unwrap();
    s.execute("edit.defineCustomShape", json!({"name": "Tri"})).unwrap();
    s
}

fn rename(s: &mut Session, shape: Value, name: &str) -> crate::Result<Value> {
    let mut params = shape;
    params["action"] = json!("rename");
    params["name"] = json!(name);
    s.execute("shape.presets.edit", params)
}

fn has(s: &Session, name: &str) -> bool {
    all_groups(s).iter().flat_map(|g| &g.items).any(|shape| shape.name == name)
}

/// 300 characters of two and four bytes, the last of the first 240 a four byte one.
fn long() -> String {
    "ä🙂".repeat(150)
}

#[test]
fn a_long_name_is_cut_and_the_answer_returns_the_stored_one() {
    let stored: String = long().chars().take(MAX_SHAPE_NAME).collect();
    // By name, by its place in a library group, and a defined shape outside the groups.
    for shape in [json!({"preset": "Heart"}), Value::Null, json!({"preset": "Tri", "group": CUSTOM_GROUP, "position": 0})] {
        let mut s = session();
        let first = s.presets().shapes[0].name.clone();
        let shape = if shape.is_null() { json!({"group": first, "position": 0}) } else { shape };
        assert_eq!(rename(&mut s, shape.clone(), &long()).unwrap()["name"], json!(stored), "{shape}");
        assert!(has(&s, &stored), "{shape}");
        let short = "é".repeat(MAX_SHAPE_NAME);
        assert_eq!(rename(&mut s, json!({"preset": stored}), &short).unwrap()["name"], json!(short), "not longer: unchanged");
        assert!(has(&s, &short));
    }
}

#[test]
fn a_taken_name_is_found_by_the_cut_one() {
    let mut s = session();
    let (first, second) = (s.presets().shapes[0].items[0].name.clone(), s.presets().shapes[0].items[1].name.clone());
    rename(&mut s, json!({"preset": first}), &long()).unwrap();
    let other_end = format!("{}x", long().chars().take(MAX_SHAPE_NAME).collect::<String>());
    let group = s.presets().shapes[0].name.clone();
    for shape in [json!({"preset": second}), json!({"group": group, "position": 1})] {
        let error = rename(&mut s, shape, &other_end).unwrap_err().to_string();
        assert!(error.contains("already exists"), "{error}");
    }
    assert!(has(&s, &second));
}

#[test]
fn group_names_and_stored_names_keep_their_length() {
    let mut s = session();
    let group = s.presets().shapes[0].name.clone();
    s.execute("shape.presets.edit", json!({"action": "renameGroup", "group": group, "name": long()})).unwrap();
    assert_eq!(s.presets().shapes[0].name, long());
    // A longer name from a library is found and can be renamed.
    s.presets_mut().shapes[0].items[0].name = long();
    assert_eq!(rename(&mut s, json!({"preset": long()}), "Short").unwrap()["name"], json!("Short"));
    assert!(has(&s, "Short"));
}
