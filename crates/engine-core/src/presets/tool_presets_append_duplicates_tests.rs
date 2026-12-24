//! #28405: Append keeps every preset's name as it is in the source, also when the list already has it. Presets that
//! share a name are separate rows, addressed by name and occurrence.

use serde_json::{Value, json};

use crate::Session;
use crate::prefs::SavedPrefsExt;
use crate::presets::PresetsExt;
use crate::presets::tools::{ToolPreset, builtin, print_size_set, type_set};

fn ink(size: f64) -> ToolPreset {
    ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"brush": {"size": size}}) }
}

fn rows(s: &Session) -> Vec<ToolPreset> {
    s.presets().tool_presets.clone()
}

fn saved(s: &mut Session) -> Value {
    s.execute("tool.presets.save", json!({})).unwrap()["data"].clone()
}

/// A session whose list is "Ink" at 20, then "Ink" at 80, the second one appended from a saved set.
fn two_inks() -> Session {
    let mut source = crate::session();
    source.presets_mut().tool_presets = vec![ink(80.0)];
    let data = saved(&mut source);
    let mut s = crate::session();
    s.presets_mut().tool_presets = vec![ink(20.0)];
    s.execute("tool.presets.load", json!({"data": data})).unwrap();
    s
}

#[test]
fn every_append_keeps_the_names_of_its_source() {
    let mut source = crate::session();
    let data = saved(&mut source);
    let appends: [(&str, Value, Vec<ToolPreset>); 4] = [
        ("tool.presets.reset", json!({"mode": "append"}), builtin()),
        ("tool.presets.load", json!({"data": data, "mode": "append"}), builtin()),
        ("tool.presets.loadSet", json!({"set": "type", "mode": "append"}), type_set()),
        ("tool.presets.loadSet", json!({"set": "printSize", "mode": "append"}), print_size_set()),
    ];
    for (id, params, set) in appends {
        for sorted in [false, true] {
            let mut s = crate::session();
            s.execute("tool.presets.sortByTool", json!({"on": sorted})).unwrap();
            let mut expected = [rows(&s), set.clone(), set.clone()].concat();
            for _ in 0..2 {
                s.execute(id, params.clone()).unwrap();
            }
            if sorted {
                crate::presets::tools::sort(&mut expected);
            }
            assert_eq!(rows(&s), expected, "{id} {params}, Sort by Tool {sorted}");
        }
    }
}

#[test]
fn an_action_on_one_of_two_same_named_presets_leaves_the_other_alone() {
    assert_eq!(rows(&two_inks()), [ink(20.0), ink(80.0)]);
    for (at, size) in [(0, 20.0), (1, 80.0)] {
        let other = ink(100.0 - size);
        let mut s = two_inks();
        s.execute("tool.presets.convert", json!({"preset": "Ink", "occurrence": at})).unwrap();
        assert_eq!(f64::from(s.tools.presets.last().unwrap().brush.size), size);
        assert_eq!(rows(&s), [ink(20.0), ink(80.0)], "converting changes no row");

        s.execute("tool.presets.edit", json!({"action": "rename", "preset": "Ink", "occurrence": at, "name": "Quill"})).unwrap();
        // A rename moves the row to its name's place among its tool's rows.
        let named = |name: &str| rows(&s).into_iter().filter(|p| p.name == name).collect::<Vec<_>>();
        assert_eq!(named("Quill"), [ToolPreset { name: "Quill".into(), ..ink(size) }]);
        assert_eq!(named("Ink"), std::slice::from_ref(&other));

        let mut s = two_inks();
        s.execute("tool.presets.edit", json!({"action": "delete", "preset": "Ink", "occurrence": at})).unwrap();
        assert_eq!(rows(&s), [other]);
        assert!(s.execute("tool.presets.edit", json!({"action": "delete", "preset": "Ink", "occurrence": 1})).is_err());
        assert_eq!(rows(&s).len(), 1, "a row that is not there deletes nothing");
    }
}

#[test]
fn selecting_one_of_two_same_named_presets_gives_its_own_options() {
    let frame = |width: f64| ToolPreset { name: "Frame".into(), tool: "rectMarquee".into(), options: json!({"toolOptions": {"marquee_width": width}}) };
    let mut s = crate::session();
    s.presets_mut().tool_presets = vec![frame(4.0)];
    let mut source = crate::session();
    source.presets_mut().tool_presets = vec![frame(5.0)];
    let data = saved(&mut source);
    s.execute("tool.presets.load", json!({"data": data})).unwrap();
    for (at, width) in [(0, 4.0), (1, 5.0)] {
        let r = s.execute("tool.presets.select", json!({"preset": "Frame", "occurrence": at})).unwrap();
        assert_eq!(r["options"], frame(width).options);
    }
}

#[test]
fn same_named_presets_survive_a_restart_and_a_saved_set() {
    let mut s = two_inks();
    let mut restarted = crate::session();
    restarted.load_prefs_json(&s.prefs_to_json()).unwrap();
    assert_eq!(rows(&restarted), rows(&s));

    let data = saved(&mut s);
    let mut loaded = crate::session();
    loaded.execute("tool.presets.load", json!({"data": data, "mode": "replace"})).unwrap();
    assert_eq!(rows(&loaded), rows(&s));
}

/// A build from before presets could share a name reads each preset's name, tool and options, keeps the first of each
/// name, and writes that list back.
#[test]
fn an_older_build_that_saves_the_preferences_loses_no_same_named_preset() {
    let crop = ToolPreset { name: "Ink".into(), tool: "crop".into(), options: json!({}) };
    let taken = ToolPreset { name: "Ink 2".into(), ..ink(5.0) };
    let list = [ink(20.0), crop.clone(), taken.clone(), ink(80.0)];
    let mut s = crate::session();
    s.presets_mut().tool_presets = list.to_vec();
    let mut file = s.prefs_value();
    let mut older: Vec<ToolPreset> = serde_json::from_value(file["presets"]["tool_presets"].take()).unwrap();
    let names: std::collections::HashSet<&str> = older.iter().map(|preset| preset.name.as_str()).collect();
    assert_eq!(names.len(), list.len(), "the older build drops none");

    // There the user renames the last one.
    older[3].name = "Quill".into();
    file["presets"]["tool_presets"] = json!(older);
    let mut back = crate::session();
    back.load_prefs_json(&file.to_string()).unwrap();
    assert_eq!(rows(&back), [ink(20.0), crop, taken, ToolPreset { name: "Quill".into(), ..ink(80.0) }]);
}

/// An older build with Sort by Tool on sorts the saved list by name: the numbers of the saved names have one width, so
/// the rows of a name keep their order past "Ink 9".
#[test]
fn an_older_build_that_sorts_the_list_keeps_the_order_of_same_named_presets() {
    let mut s = crate::session();
    s.presets_mut().tool_presets_sorted = true;
    s.presets_mut().tool_presets = (1..=12).map(|size| ink(f64::from(size))).collect();
    let mut file = s.prefs_value();
    let mut older: Vec<ToolPreset> = serde_json::from_value(file["presets"]["tool_presets"].take()).unwrap();
    older.sort_by_cached_key(|preset| preset.name.to_lowercase());
    file["presets"]["tool_presets"] = json!(older);
    let mut back = crate::session();
    back.load_prefs_json(&file.to_string()).unwrap();
    assert_eq!(rows(&back), rows(&s));
}

/// A preset file written from what an older build kept (a numbered name and the marker `to_saved` left in its options)
/// gives its real name back when it is loaded or imported, and the marker never stays in the list.
#[test]
fn a_preset_file_from_an_older_build_gets_its_real_names_back() {
    let mut s = crate::session();
    s.presets_mut().tool_presets = vec![ink(20.0), ink(80.0)];
    let file = s.prefs_value();
    let older = file["presets"]["tool_presets"].clone();
    assert_eq!(older[1]["name"], "Ink 2", "saved under a numbered name");
    let data = json!({"format": crate::edit_menu_cmds::PRESET_FORMAT, "version": 1, "toolPresets": older});
    let mut loaded = crate::session();
    loaded.presets_mut().tool_presets = vec![];
    let encoded = photocraft_paint::tile::b64_encode(data.to_string().as_bytes());
    loaded.execute("tool.presets.load", json!({"data": encoded, "mode": "replace"})).unwrap();
    assert_eq!(rows(&loaded), [ink(20.0), ink(80.0)]);

    let mut imported = crate::session();
    imported.presets_mut().tool_presets = vec![ink(5.0)];
    imported.execute("edit.presets.exportImportPresets", json!({"action": "import", "kinds": ["tools"], "data": data})).unwrap();
    assert_eq!(rows(&imported), [ink(20.0), ink(80.0)]);
}

#[test]
fn a_new_preset_cannot_use_the_key_that_marks_a_saved_name() {
    let mut s = crate::session();
    let options = json!({"sameNamePreset": {"name": "Foo", "as": "Bar"}});
    assert!(s.execute("tool.presets.new", json!({"name": "Bar", "tool": "crop", "options": options})).is_err());
    assert!(s.presets().tool_presets.iter().all(|preset| preset.name != "Bar"));
}

#[test]
fn a_new_preset_still_gets_a_numbered_name() {
    let mut s = two_inks();
    let r = s.execute("tool.presets.new", json!({"name": "Ink", "tool": "brush", "options": {}})).unwrap();
    assert_eq!(r["name"], "Ink 2");
}

#[test]
fn the_list_gives_the_occurrence_that_addresses_each_row_also_when_filtered() {
    let mut s = crate::session();
    // Without brush options: `tools.setBrush` is not registered in this crate's test session.
    let row = |tool: &str| ToolPreset { name: "Ink".into(), tool: tool.into(), options: json!({}) };
    s.presets_mut().tool_presets = vec![row("brush"), row("crop"), row("brush")];
    for (tool, rows) in [("crop", 1), ("brush", 2)] {
        let listed = s.execute("tool.presets.list", json!({"tool": tool})).unwrap()["presets"].as_array().unwrap().clone();
        assert_eq!(listed.len(), rows);
        for row in listed {
            let picked = s.execute("tool.presets.select", json!({"preset": row["name"], "occurrence": row["occurrence"]})).unwrap();
            assert_eq!(picked["tool"], tool, "{row}");
        }
    }
}

#[test]
fn a_built_in_that_shares_its_name_and_tool_is_exported_with_its_namesake() {
    let id = "edit.presets.exportImportPresets";
    let stock = builtin().remove(0);
    let mut custom = stock.clone();
    custom.options = json!({});
    for pair in [[stock.clone(), custom.clone()], [custom, stock.clone()], [stock.clone(), stock.clone()]] {
        let mut source = crate::session();
        source.presets_mut().tool_presets = pair.to_vec();
        let data = source.execute(id, json!({"action": "export", "kinds": ["tools"]})).unwrap()["data"].clone();
        let mut s = crate::session();
        s.presets_mut().tool_presets = vec![stock.clone()];
        s.execute(id, json!({"action": "import", "kinds": ["tools"], "data": data})).unwrap();
        assert_eq!(rows(&s), pair);
    }
}

#[test]
fn export_and_import_keep_same_named_presets() {
    let id = "edit.presets.exportImportPresets";
    let crop = ToolPreset { name: "Ink".into(), tool: "crop".into(), options: json!({}) };
    let source_rows = vec![ink(20.0), crop.clone(), ink(80.0)];
    let mut source = crate::session();
    source.presets_mut().tool_presets = source_rows.clone();
    let data = source.execute(id, json!({"action": "export", "kinds": ["tools"]})).unwrap()["data"].clone();
    let cases = [(vec![], source_rows.clone()), (vec![ink(5.0)], source_rows.clone()), (vec![crop.clone(), ink(5.0)], vec![crop, ink(20.0), ink(80.0)])];
    for (before, after) in cases {
        let mut s = crate::session();
        s.presets_mut().tool_presets = before;
        // Importing the same file again replaces its own rows.
        for _ in 0..2 {
            s.execute(id, json!({"action": "import", "kinds": ["tools"], "data": data})).unwrap();
            assert_eq!(rows(&s), after);
        }
    }
}
