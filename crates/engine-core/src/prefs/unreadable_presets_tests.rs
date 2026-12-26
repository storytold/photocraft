//! A preset library in the settings file with an entry this version can't read (a damaged one, or one a newer version
//! wrote) keeps its other entries when the file is loaded and saved again, and the load reports the library.

use craft::settings::{Location, OpenOptions, SettingsStore};
use serde_json::{Value, json};

use super::saved::{SavedPrefs, SavedPrefsExt};
use crate::presets::PresetsExt;

type Store = SettingsStore<SavedPrefs>;

fn open(dir: &std::path::Path) -> Store {
    Store::open_with(OpenOptions::new(Location::Dir(dir.to_path_buf()))).0
}

/// The built-in libraries spelled out, as a file with user presets holds them.
fn libraries() -> Value {
    let session = crate::session();
    let mut presets = session.presets().to_json(&session);
    super::strip_nulls(&mut presets);
    presets
}

/// Starts a session on a file holding `presets`, changes an unrelated preference, saves, and returns what the load
/// reported and the presets the file then holds.
fn after_a_save(presets: Value) -> (Vec<String>, Value) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open(dir.path());
    store.update(|saved| saved.presets = presets);
    store.flush().unwrap();

    let mut store = open(dir.path());
    let mut session = crate::session();
    let reported = session.set_saved_prefs(store.get().clone()).iter().map(super::InvalidPref::path).collect();
    super::saved::settle_loaded(&mut store, &session);
    session.prefs.edit(|p| p.file_handling.recent_file_count += 1);
    let saved = session.saved_prefs();
    assert!(store.update(|p| *p = saved));
    store.flush().unwrap();
    (reported, open(dir.path()).get().presets.clone())
}

#[test]
fn an_unreadable_entry_does_not_take_its_library_with_it() {
    for (library, list) in [("gradients", "items"), ("styles", "items"), ("shapes", "items"), ("pattern_groups", "items"), ("swatches", "entries")] {
        let mut presets = libraries();
        let groups = presets[library].as_array_mut().unwrap();
        let full = groups.iter().find(|g| g[list].as_array().is_some_and(|items| items.len() > 1)).unwrap().clone();
        let good = full[list].as_array().unwrap().clone();
        let bad = json!({"writtenBy": "a newer version"});
        let mut mine = full;
        mine["name"] = json!("Mine");
        mine[list].as_array_mut().unwrap().insert(1, bad.clone());
        *groups = vec![mine, json!("not a group")];

        let (reported, saved) = after_a_save(presets);
        let groups = saved[library].as_array().unwrap_or_else(|| panic!("{library}: the whole library is gone"));
        assert_eq!(groups.len(), 1, "{library}");
        assert_eq!(groups[0]["name"], "Mine", "{library}");
        assert_eq!(groups[0][list].as_array().unwrap().len(), good.len(), "{library}: every readable entry stays");
        assert_eq!(reported, [format!("presets.{library}")]);
    }
}

#[test]
fn an_unreadable_entry_in_a_subgroup_leaves_the_rest_of_the_tree() {
    let mut presets = libraries();
    let good = presets["gradients"][0]["items"][0].clone();
    presets["gradients"] = json!([{"name": "Outer", "items": [good], "subgroups": [{"name": "Inner", "items": [7, good]}, 7]}]);
    let (reported, saved) = after_a_save(presets);
    assert_eq!(reported, ["presets.gradients"]);
    let outer = &saved["gradients"][0];
    assert_eq!(outer["items"].as_array().unwrap().len(), 1);
    assert_eq!(outer["subgroups"].as_array().unwrap().len(), 1);
    assert_eq!(outer["subgroups"][0]["items"].as_array().unwrap().len(), 1);
}

/// The lists read entry by entry left a bad entry out without a word, so nothing said it was gone from the file.
#[test]
fn a_list_that_leaves_an_entry_out_is_reported() {
    for library in ["tool_presets", "documents", "export_presets", "contours", "curves_presets", "custom_shapes"] {
        for damaged in [json!([7]), json!("not a list")] {
            let mut presets = libraries();
            presets[library] = damaged.clone();
            assert_eq!(after_a_save(presets).0, [format!("presets.{library}")], "{damaged}");
        }
    }
}

#[test]
fn presets_that_are_not_a_table_are_reported() {
    for damaged in [json!("not a table"), json!([1])] {
        assert_eq!(after_a_save(damaged.clone()).0, ["presets"], "{damaged}");
    }
}

/// A newer version's library is not written back, so it is reported like one that can't be read.
#[test]
fn a_library_this_version_does_not_know_is_reported() {
    let mut presets = libraries();
    presets["brush_poses"] = json!([{"name": "Mine"}]);
    assert_eq!(after_a_save(presets).0, ["presets.brush_poses"]);
}

#[test]
fn readable_libraries_are_not_reported() {
    assert!(after_a_save(libraries()).0.is_empty());
    assert!(after_a_save(Value::Null).0.is_empty(), "no presets saved");
}
