//! #32118: a new style stands outside the groups, after the last one, unless the call names a group.

use serde_json::{Value, json};

use crate::Session;
use crate::presets::PresetsExt;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

fn new_style(s: &mut Session, params: Value) -> Value {
    let mut call = json!({"effects": [["stroke", {"size": 3}]]});
    call.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    s.execute("style.presets.new", call).unwrap()
}

fn names(presets: &Value) -> Vec<String> {
    presets.as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_owned()).collect()
}

fn ungrouped(s: &mut Session) -> Vec<String> {
    names(&s.execute("style.presets.list", json!({})).unwrap()["ungrouped"])
}

fn group(s: &mut Session, name: &str) -> Vec<String> {
    let list = s.execute("style.presets.list", json!({})).unwrap();
    names(&list["groups"].as_array().unwrap().iter().find(|g| g["name"] == name).unwrap()["presets"])
}

#[test]
fn a_new_style_stands_outside_the_groups_and_is_found_by_name() {
    let mut s = session();
    let library = s.presets().styles.clone();
    let groups = |s: &mut Session| s.execute("style.presets.list", json!({})).unwrap()["groups"].clone();
    let before = groups(&mut s);
    assert_eq!(new_style(&mut s, json!({"name": "Mine"}))["group"], Value::Null);
    new_style(&mut s, json!({"name": "Mine"}));
    assert_eq!(ungrouped(&mut s), ["Mine", "Mine 2"]);
    assert_eq!(groups(&mut s), before, "no group changes, and none is added");

    s.execute("style.presets.edit", json!({"action": "rename", "preset": "Mine 2", "name": "Yours"})).unwrap();
    s.execute("style.presets.apply", json!({"preset": "Yours"})).unwrap();
    assert_eq!(s.execute("style.presets.exportAsl", json!({"styles": ["Mine", "Yours"]})).unwrap()["count"], 2);

    // The next launch reads the settings file.
    let saved = s.presets().to_saved_json(&s);
    let mut next = session();
    next.load_saved_presets_json(saved);
    assert_eq!(ungrouped(&mut next), ["Mine", "Yours"]);

    next.execute("style.presets.edit", json!({"action": "move", "preset": "Mine", "to": "Buttons"})).unwrap();
    assert_eq!(ungrouped(&mut next), ["Yours"]);
    assert_eq!(group(&mut next, "Buttons").last().map(String::as_str), Some("Mine"));
    next.execute("style.presets.edit", json!({"action": "delete", "preset": ["Mine", "Yours"]})).unwrap();
    assert!(next.presets().styles == library, "nothing of them is left in the library");
}

#[test]
fn a_new_style_goes_into_the_group_the_call_names() {
    let mut s = session();
    assert_eq!(new_style(&mut s, json!({"name": "Mine", "group": "Buttons"}))["group"], "Buttons");
    new_style(&mut s, json!({"name": "Yours", "group": "New Group"}));
    assert_eq!(group(&mut s, "Buttons").last().map(String::as_str), Some("Mine"));
    assert_eq!(group(&mut s, "New Group"), ["Yours"]);
    assert!(ungrouped(&mut s).is_empty());
}
