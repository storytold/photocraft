//! #17820: tool preset sets. Reset and the bundled sets replace the list or append to it, Save Tool Presets writes every
//! preset to a file that Load appends and the panel menu lists by name, and a broken file changes nothing.

use serde_json::{Value, json};

use crate::Session;
use crate::prefs::SavedPrefsExt;
use crate::presets::PresetsExt;
use crate::presets::tools::{ToolPreset, builtin, print_size_set, type_set};

fn names(s: &Session) -> Vec<String> {
    s.presets().tool_presets.iter().map(|p| p.name.clone()).collect()
}

fn mine() -> Vec<ToolPreset> {
    [("Mine brush", "brush"), ("Mine crop", "crop"), ("Healing 30 px", "healing")]
        .map(|(name, tool)| ToolPreset { name: name.into(), tool: tool.into(), options: json!({"toolOptions": {"x": name}}) })
        .into()
}

/// A session whose list is [`mine`].
fn session_with_mine() -> Session {
    let mut s = crate::session();
    s.presets_mut().tool_presets = mine();
    s
}

fn saved_sets(s: &mut Session) -> Vec<(String, String)> {
    let r = s.execute("tool.presets.list", json!({})).unwrap();
    r["sets"].as_array().unwrap().iter().map(|set| (set["name"].as_str().unwrap().to_string(), set["path"].as_str().unwrap().to_string())).collect()
}

#[test]
fn reset_replaces_with_the_defaults_or_appends_them_after_the_list() {
    let mut s = session_with_mine();
    s.execute("tool.presets.reset", json!({})).unwrap();
    assert_eq!(s.presets().tool_presets, builtin(), "OK puts the defaults in place of the list");

    let mut s = session_with_mine();
    let r = s.execute("tool.presets.reset", json!({"mode": "append"})).unwrap();
    let after = s.presets().tool_presets.clone();
    assert_eq!(r["added"], builtin().len());
    assert_eq!(after.len(), mine().len() + builtin().len(), "Append keeps every row, duplicates too");
    assert_eq!(after[..mine().len()], mine()[..], "the current presets keep their places");
    for (added, default) in after[mine().len()..].iter().zip(builtin()) {
        assert_eq!((&added.tool, &added.options), (&default.tool, &default.options), "{} follows in the defaults' order", added.name);
    }
    // A default whose name is in the list already comes in under a numbered name, so each row stays selectable.
    assert!(names(&s).contains(&"Healing 30 px 2".to_string()), "{:?}", names(&s));

    let before = s.presets().tool_presets.clone();
    assert!(s.execute("tool.presets.reset", json!({"mode": "merge"})).is_err());
    assert_eq!(s.presets().tool_presets, before, "a refused reset changes nothing");
}

#[test]
fn the_type_set_is_type_presets_of_fonts_every_install_has() {
    let mut s = session_with_mine();
    s.execute("tool.presets.loadSet", json!({"set": "type", "mode": "replace"})).unwrap();
    let set = s.presets().tool_presets.clone();
    assert_eq!(set, type_set());
    assert!(set.len() > 1);
    let mut unique = names(&s);
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), set.len(), "every row has its own name");
    for p in &set {
        assert_eq!(p.tool, "type", "{}", p.name);
        let o = &p.options["toolOptions"];
        let family = o["type_font"].as_str().unwrap();
        assert!(["Inter", "JetBrains Mono"].contains(&family), "{}: a bundled family", p.name);
        assert!(o["type_style"].is_string() && o["type_size"].as_f64().is_some_and(|size| size > 0.0), "{}", p.name);
        let size = o["type_size"].as_f64().unwrap();
        assert!(p.name.contains(family) && p.name.contains(&format!("{size} pt")), "{} names its font and size", p.name);
    }

    let mut s = session_with_mine();
    s.execute("tool.presets.loadSet", json!({"set": "type", "mode": "append"})).unwrap();
    assert_eq!(s.presets().tool_presets[..mine().len()], mine()[..], "Append keeps the list ahead of the set");
}

#[test]
fn with_sort_by_tool_on_a_set_comes_in_sorted() {
    for (set, params) in [
        ("defaults", json!({"mode": "append"})),
        ("printSize", json!({"set": "printSize", "mode": "append"})),
        ("type", json!({"set": "type", "mode": "replace"})),
    ] {
        let mut s = session_with_mine();
        s.execute("tool.presets.sortByTool", json!({"on": true})).unwrap();
        let id = if set == "defaults" { "tool.presets.reset" } else { "tool.presets.loadSet" };
        s.execute(id, params.clone()).unwrap();
        let mut sorted = s.presets().tool_presets.clone();
        crate::presets::tools::sort(&mut sorted);
        assert_eq!(s.presets().tool_presets, sorted, "{id} {params}: the list stays in tool order");
    }
}

#[test]
fn save_writes_every_preset_and_load_appends_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("My Tools.pcpresets").to_string_lossy().into_owned();
    let mut s = session_with_mine();
    let r = s.execute("tool.presets.save", json!({"path": path})).unwrap();
    assert_eq!(r["count"], mine().len());
    // Current Tool Only is the panel's filter: the file holds every preset whatever the panel shows.
    assert_eq!(saved_sets(&mut s), [("My Tools".to_string(), path.clone())], "the saved set is listed at once, by name");

    let mut t = crate::session();
    let r = t.execute("tool.presets.load", json!({"path": path})).unwrap();
    assert_eq!(r["added"], mine().len());
    let loaded = t.presets().tool_presets.clone();
    assert_eq!(loaded[..builtin().len()], builtin()[..], "Load appends: the list keeps its rows");
    let added = &loaded[builtin().len()..];
    assert_eq!(added.len(), mine().len());
    for (got, want) in added.iter().zip(mine()) {
        assert_eq!((&got.tool, &got.options), (&want.tool, &want.options), "{} comes back as saved", want.name);
    }
    assert!(added.iter().any(|p| p.name == "Healing 30 px 2"), "a taken name is numbered: {:?}", names(&t));

    // Loading it again keeps the duplicates.
    t.execute("tool.presets.load", json!({"path": path})).unwrap();
    assert_eq!(t.presets().tool_presets.len(), builtin().len() + 2 * mine().len());

    // Replace puts the file's presets in place of the list.
    t.execute("tool.presets.load", json!({"path": path, "mode": "replace"})).unwrap();
    assert_eq!(t.presets().tool_presets, mine());
}

#[test]
fn the_saved_sets_survive_a_restart_and_listing_one_does_not_write_it() {
    let dir = tempfile::tempdir().unwrap();
    let written = dir.path().join("b set.pcpresets").to_string_lossy().into_owned();
    let mut s = session_with_mine();
    s.execute("tool.presets.save", json!({"path": written})).unwrap();
    // The app writes the file through its own file service and then only lists it.
    let listed = dir.path().join("A set.pcpresets").to_string_lossy().into_owned();
    s.execute("tool.presets.save", json!({"path": listed, "listOnly": true})).unwrap();
    assert!(!std::path::Path::new(&listed).exists(), "listOnly writes nothing");
    // Saving one again lists it once.
    s.execute("tool.presets.save", json!({"path": written})).unwrap();
    let sets = saved_sets(&mut s);
    assert_eq!(sets, [("A set".to_string(), listed.clone()), ("b set".to_string(), written.clone())], "by name, each once");

    let mut t = crate::session();
    t.load_prefs_json(&s.prefs_to_json()).unwrap();
    assert_eq!(saved_sets(&mut t), sets, "a new session lists the same sets");
}

#[test]
fn save_without_a_path_hands_back_the_file_and_lists_nothing() {
    let mut s = session_with_mine();
    let r = s.execute("tool.presets.save", json!({})).unwrap();
    assert!(saved_sets(&mut s).is_empty());
    let data = r["data"].as_str().unwrap().to_string();
    let mut t = crate::session();
    t.execute("tool.presets.load", json!({"data": data, "mode": "replace"})).unwrap();
    assert_eq!(t.presets().tool_presets, mine());
}

#[test]
fn a_broken_file_is_refused_and_changes_nothing() {
    let b64 = |v: &[u8]| photocraft_paint::tile::b64_encode(v);
    let file = |tool_presets: Value| b64(json!({"format": "photocraft-presets", "version": 1, "toolPresets": tool_presets}).to_string().as_bytes());
    let broken = [
        b64(b"not a preset file"),
        b64(json!({"format": "other", "version": 1, "toolPresets": [{"name": "A", "tool": "brush", "options": {}}]}).to_string().as_bytes()),
        file(json!([])),
        file(json!([{"name": "Good", "tool": "brush", "options": {}}, {"name": " ", "tool": "brush", "options": {}}])),
        file(json!([{"name": "Good", "tool": "brush", "options": {}}, {"name": "No tool", "tool": "", "options": {}}])),
        file(json!([{"name": "Good", "tool": "brush", "options": {}}, {"name": "Bad options", "tool": "brush", "options": 3}])),
    ];
    let mut s = session_with_mine();
    let before = s.presets().tool_presets.clone();
    for data in broken {
        assert!(s.execute("tool.presets.load", json!({"data": data})).is_err(), "{data}");
        assert_eq!(s.presets().tool_presets, before, "{data}: the list is unchanged");
    }
    let good = file(json!([{"name": "Good", "tool": "brush", "options": {}}]));
    assert!(s.execute("tool.presets.load", json!({"data": good, "mode": "merge"})).is_err());
    assert!(s.execute("tool.presets.load", json!({"path": "/no/such/Tools.pcpresets"})).is_err());
    assert_eq!(s.presets().tool_presets, before);
    // The control is a good file, which loads.
    s.execute("tool.presets.load", json!({"data": good})).unwrap();
    assert_eq!(s.presets().tool_presets.len(), before.len() + 1);
}

#[test]
fn a_load_past_the_cap_is_refused_as_a_whole() {
    let mut s = crate::session();
    let full: Vec<Value> =
        (0..crate::presets::tools::MAX_PRESETS - print_size_set().len() + 1).map(|i| json!({"name": format!("P{i}"), "tool": "brush"})).collect();
    s.load_presets_json(json!({ "tool_presets": full }));
    let data = s.execute("tool.presets.save", json!({})).unwrap()["data"].as_str().unwrap().to_string();
    let before = s.presets().tool_presets.clone();
    assert!(s.execute("tool.presets.load", json!({"data": data})).is_err());
    assert!(s.execute("tool.presets.reset", json!({"mode": "append"})).is_err());
    assert_eq!(s.presets().tool_presets, before);
    // Replace fits: the file is the whole list.
    s.execute("tool.presets.load", json!({"data": data, "mode": "replace"})).unwrap();
    assert_eq!(s.presets().tool_presets, before);
}

#[test]
fn type_set_append_still_numbers_taken_names() {
    let mut s = crate::session();
    for _ in 0..2 {
        s.execute("tool.presets.loadSet", json!({"set": "type", "mode": "append"})).unwrap();
    }
    let names = names(&s);
    let first = &type_set()[0].name;
    assert!(names.contains(first));
    assert!(names.contains(&format!("{first} 2")));
}
