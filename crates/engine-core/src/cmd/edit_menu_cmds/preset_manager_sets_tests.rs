//! #26029: the Preset Manager's gear menu resets, replaces or appends the contours and the tool presets. The contours
//! reset to the defaults and take the named set through engine commands, and both lists say whether they differ from
//! when they were last loaded or saved, so the save question is asked only then.

use serde_json::{Value, json};

use crate::Session;
use crate::prefs::SavedPrefsExt;
use crate::presets::PresetsExt;

fn user_contours(s: &mut Session) -> Vec<String> {
    let v = s.execute("layer.layerStyle.contours.list", json!({})).unwrap();
    v["contours"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect()
}

fn set_names() -> Vec<String> {
    use photocraft_doc::Contour;
    crate::contour_lib_cmds::contour_set()
        .into_iter()
        .map(|c| match c {
            Contour::Custom { name, .. } => name,
            Contour::Linear => "Linear".to_string(),
        })
        .collect()
}

fn changed(s: &mut Session, list: &str) -> bool {
    let v: Value = s.execute(list, json!({})).unwrap();
    v["changed"].as_bool().unwrap_or_else(|| panic!("{list} says whether the list changed: {v}"))
}

fn mine() -> Session {
    let mut s = crate::session();
    s.execute("layer.layerStyle.contours.new", json!({"contour": "Gaussian", "name": "Mine"})).unwrap();
    s
}

#[test]
fn the_named_contour_set_replaces_or_follows_the_user_contours() {
    let set = set_names();
    assert!(!set.is_empty(), "the named set holds contours");
    assert!(set.iter().all(|n| crate::layer_style::builtin_contour(n).is_none()), "none is named as a standard contour: {set:?}");

    let mut s = mine();
    s.execute("layer.layerStyle.contours.loadSet", json!({"set": "contours", "mode": "append"})).unwrap();
    assert_eq!(user_contours(&mut s), [vec!["Mine".to_string()], set.clone()].concat(), "Append adds the set after the user contours");

    let mut s = mine();
    s.execute("layer.layerStyle.contours.loadSet", json!({"set": "contours", "mode": "replace"})).unwrap();
    assert_eq!(user_contours(&mut s), set, "Replace makes the set the user contours");

    let before = user_contours(&mut s);
    for p in [json!({"set": "contours"}), json!({"set": "nope", "mode": "replace"}), json!({"mode": "replace"}), json!({"set": "contours", "mode": "x"})] {
        assert!(s.execute("layer.layerStyle.contours.loadSet", p.clone()).is_err(), "{p}");
        assert_eq!(user_contours(&mut s), before, "a refused set changes nothing: {p}");
    }
}

#[test]
fn contours_reset_to_the_defaults_or_append_them() {
    let mut s = mine();
    s.execute("layer.layerStyle.contours.reset", json!({})).unwrap();
    assert!(user_contours(&mut s).is_empty(), "Reset leaves only the standard contours");
    let rows = s.execute("edit.presets.presetManager", json!({"kind": "contours"})).unwrap()["contours"].as_array().unwrap().len();
    assert_eq!(rows, crate::layer_style::CONTOURS.len(), "the Preset Manager lists the standard contours alone");

    let mut s = mine();
    s.execute("layer.layerStyle.contours.reset", json!({"mode": "append"})).unwrap();
    let after = user_contours(&mut s);
    assert_eq!(after.first().map(String::as_str), Some("Mine"), "Append keeps the user contours first");
    assert_eq!(after.len(), 1 + crate::layer_style::CONTOURS.len(), "and adds the defaults after them");
    assert!(after.iter().skip(1).all(|n| crate::layer_style::builtin_contour(n).is_none()), "each copy has a name of its own: {after:?}");

    let before = user_contours(&mut s);
    assert!(s.execute("layer.layerStyle.contours.reset", json!({"mode": 3})).is_err());
    assert_eq!(user_contours(&mut s), before);
}

#[test]
fn the_tool_presets_are_changed_only_after_an_edit_since_the_last_load_or_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Mine.pcpresets").to_string_lossy().into_owned();
    let list = "tool.presets.list";
    let mut s = crate::session();
    assert!(!changed(&mut s, list), "the list a session starts with is unchanged");
    s.execute("tool.presets.new", json!({"name": "Mine", "tool": "crop", "options": {}})).unwrap();
    assert!(changed(&mut s, list), "a new preset changes it");
    s.execute("tool.presets.save", json!({"path": path, "listOnly": true})).unwrap();
    assert!(changed(&mut s, list), "listing a path does not save the current presets");
    s.execute("tool.presets.save", json!({"path": path})).unwrap();
    assert!(!changed(&mut s, list), "saving makes it the saved state");
    s.execute("tool.presets.edit", json!({"action": "rename", "preset": "Mine", "name": "Yours"})).unwrap();
    assert!(changed(&mut s, list), "a rename changes it");
    s.execute("tool.presets.loadSet", json!({"set": "type", "mode": "append"})).unwrap();
    assert!(changed(&mut s, list), "an append keeps the presets no file has: the list is still changed");
    s.execute("tool.presets.loadSet", json!({"set": "printSize", "mode": "append"})).unwrap();
    assert!(changed(&mut s, list), "a second append leaves it changed too");
    s.execute("tool.presets.loadSet", json!({"set": "type", "mode": "replace"})).unwrap();
    assert!(!changed(&mut s, list), "a set in place of the list makes the result the loaded state");
    s.execute("tool.presets.loadSet", json!({"set": "printSize", "mode": "append"})).unwrap();
    assert!(!changed(&mut s, list), "an append onto an unchanged list is a load");
    s.execute("tool.presets.new", json!({"name": "Yours", "tool": "crop", "options": {}})).unwrap();
    assert!(changed(&mut s, list), "a new preset changes it again");
    s.execute("tool.presets.reset", json!({})).unwrap();
    assert!(!changed(&mut s, list), "a reset is a load");
    s.execute("tool.presets.new", json!({"name": "Again", "tool": "crop", "options": {}})).unwrap();
    s.execute("tool.presets.load", json!({"path": path, "mode": "replace"})).unwrap();
    assert!(!changed(&mut s, list), "a loaded file is a load");

    // The presets the settings file restores are the loaded state of a new session.
    s.execute("tool.presets.new", json!({"name": "Kept", "tool": "crop", "options": {}})).unwrap();
    let saved = s.presets().to_saved_json(&s);
    let mut t = crate::session();
    t.load_saved_presets_json(saved);
    assert!(t.presets().tool_presets.iter().any(|p| p.name == "Kept"), "the settings file brought the presets back");
    assert!(!changed(&mut t, list), "the restored presets are unchanged");
}

#[test]
fn the_user_contours_are_changed_only_after_an_edit_since_the_last_load_or_save() {
    let list = "layer.layerStyle.contours.list";
    let mut s = crate::session();
    assert!(!changed(&mut s, list), "the empty library a session starts with is unchanged");
    s.execute("layer.layerStyle.contours.new", json!({"contour": "Gaussian", "name": "Mine"})).unwrap();
    assert!(changed(&mut s, list), "a new contour changes it");
    let data = s.execute("layer.layerStyle.contours.save", json!({})).unwrap()["data"].clone();
    assert!(changed(&mut s, list), "returning bytes does not write a file");
    assert!(s.execute("layer.layerStyle.contours.save", json!({"written": true})).is_err(), "a written file needs its path");
    assert!(s.execute("layer.layerStyle.contours.save", json!({"path": "Mine.shc", "written": true, "names": ["Mine"]})).is_err(), "and is the whole library");
    assert!(changed(&mut s, list), "a refused record marks nothing");
    let written = s.execute("layer.layerStyle.contours.save", json!({"path": "Written.shc", "written": true})).unwrap();
    assert_eq!(written["path"], "Written.shc", "nothing is written: the caller's own file is recorded");
    assert!(!changed(&mut s, list), "a file the caller wrote from the bytes makes the library the saved state");
    s.execute("layer.layerStyle.contours.new", json!({"contour": "Cone", "name": "Next"})).unwrap();
    assert!(changed(&mut s, list));
    s.execute("layer.layerStyle.contours.delete", json!({"name": "Next"})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    s.execute("layer.layerStyle.contours.save", json!({"path": dir.path().join("Mine.shc")})).unwrap();
    assert!(!changed(&mut s, list), "writing the whole library makes it the saved state");
    s.execute("layer.layerStyle.contours.delete", json!({"name": "Mine"})).unwrap();
    assert!(changed(&mut s, list), "a delete changes it");
    s.execute("layer.layerStyle.contours.load", json!({"data": data, "mode": "replace"})).unwrap();
    assert!(!changed(&mut s, list), "a loaded file is a load");
    s.execute("edit.presets.presetManager", json!({"action": "rename", "kind": "contours", "index": crate::layer_style::CONTOURS.len(), "newName": "Renamed"}))
        .unwrap();
    assert!(changed(&mut s, list), "a Preset Manager rename changes it");
    s.execute("layer.layerStyle.contours.loadSet", json!({"set": "contours", "mode": "replace"})).unwrap();
    assert!(!changed(&mut s, list), "a set is a load");
    s.execute("layer.layerStyle.contours.new", json!({"contour": "Cone", "name": "More"})).unwrap();
    s.execute("layer.layerStyle.contours.reset", json!({})).unwrap();
    assert!(!changed(&mut s, list), "a reset is a load");

    s.execute("layer.layerStyle.contours.new", json!({"contour": "Cone", "name": "Later"})).unwrap();
    s.execute("layer.layerStyle.contours.loadSet", json!({"set": "contours", "mode": "append"})).unwrap();
    assert!(changed(&mut s, list), "an append keeps the contours no file has: the library is still changed");
    s.execute("layer.layerStyle.contours.reset", json!({"mode": "append"})).unwrap();
    assert!(changed(&mut s, list), "a reset that appends keeps it changed too");
    s.execute("layer.layerStyle.contours.load", json!({"data": data, "mode": "append"})).unwrap();
    assert!(changed(&mut s, list), "so does an appended file");
    s.execute("layer.layerStyle.contours.reset", json!({})).unwrap();
    s.execute("layer.layerStyle.contours.loadSet", json!({"set": "contours", "mode": "append"})).unwrap();
    assert!(!changed(&mut s, list), "an append onto an unchanged library is a load");
}

#[test]
fn a_settings_merge_leaves_an_edited_list_changed_and_a_list_as_it_was_loaded_unchanged() {
    let mut s = crate::session();
    s.execute("tool.presets.new", json!({"name": "Mine", "tool": "crop", "options": {}})).unwrap();
    s.execute("layer.layerStyle.contours.new", json!({"contour": "Gaussian", "name": "Mine"})).unwrap();
    // What another window's settings file merged with this window's edits holds: the edits too.
    let merged = s.saved_prefs();
    s.set_saved_prefs(merged.clone());
    assert!(s.presets().tool_presets.iter().any(|p| p.name == "Mine"), "the merge kept the new tool preset");
    assert!(changed(&mut s, "tool.presets.list"), "a merge does not make the edited tool presets the loaded ones");
    assert!(changed(&mut s, "layer.layerStyle.contours.list"), "nor the edited contours");

    // A window that has not edited them takes the file's lists as loaded, as at startup.
    let mut t = crate::session();
    t.set_saved_prefs(merged);
    assert!(t.presets().tool_presets.iter().any(|p| p.name == "Mine"), "the file's presets came in");
    assert!(!changed(&mut t, "tool.presets.list"), "the file's tool presets are the loaded ones");
    assert!(!changed(&mut t, "layer.layerStyle.contours.list"), "so are its contours");
}
