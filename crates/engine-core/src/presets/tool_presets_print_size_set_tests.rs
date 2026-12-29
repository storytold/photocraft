//! #19810: the bundled print-size set holds five Rectangular Marquee presets and then five Crop
//! presets of the same sizes; Replace leaves exactly the set and Append adds it after the last row.

use serde_json::{Value, json};

use crate::Session;
use crate::prefs::SavedPrefsExt;
use crate::prefs::Unit;
use crate::presets::PresetsExt;
use crate::presets::tools::{MAX_PRESETS, ToolPreset, builtin, print_size_set};

fn listed(s: &mut Session, tool: Option<&str>) -> Vec<(String, String)> {
    let params = tool.map_or_else(|| json!({}), |t| json!({ "tool": t }));
    let r = s.execute("tool.presets.list", params).unwrap();
    r["presets"].as_array().unwrap().iter().map(|p| (p["name"].as_str().unwrap().to_string(), p["tool"].as_str().unwrap().to_string())).collect()
}

fn rows(presets: &[ToolPreset]) -> Vec<(String, String)> {
    presets.iter().map(|p| (p.name.clone(), p.tool.clone())).collect()
}

fn load(s: &mut Session, mode: &str) -> Value {
    s.execute("tool.presets.loadSet", json!({"set": "printSize", "mode": mode})).unwrap()
}

/// A marquee preset's Fixed Size in its own units, as the options bar shows it at 300 ppi.
fn marquee_size(p: &ToolPreset) -> (f64, f64, String) {
    let o = &p.options["toolOptions"];
    assert_eq!(o["marquee_style"], "fixedSize", "{}", p.name);
    let unit = o["marquee_unit"].as_str().unwrap();
    assert_eq!(o["marquee_height_unit"], unit, "{}: both fields show one unit", p.name);
    let u = Unit::parse(unit).unwrap();
    let show = |key: &str| u.from_px(o[key].as_f64().unwrap(), 300.0, 0.0, 72.0);
    (show("marquee_width"), show("marquee_height"), u.suffix().to_string())
}

/// A crop preset's W x H as typed lengths.
fn crop_size(p: &ToolPreset) -> (f64, f64, String) {
    let o = &p.options["toolOptions"];
    assert_eq!(o["crop_ratio"], "whr", "{}: the crop keeps a width and height", p.name);
    let side = |key: &str| Unit::parse_length(o[key].as_str().unwrap()).unwrap();
    let ((w, wu), (h, hu)) = (side("crop_width"), side("crop_height"));
    assert_eq!(wu, hu, "{}", p.name);
    (w, h, wu.unwrap().suffix().to_string())
}

#[test]
fn replace_leaves_the_marquee_presets_then_the_crop_presets_of_the_same_sizes() {
    let mut s = crate::session();
    s.execute("tool.presets.new", json!({"name": "Mine", "tool": "brush", "options": {}})).unwrap();
    load(&mut s, "replace");
    let set = print_size_set();
    assert_eq!(listed(&mut s, None), rows(&set), "Replace lists exactly the set, in set order");
    assert_eq!(s.presets().tool_presets, set, "with the set's options");

    let (marquees, crops) = set.split_at(set.len() / 2);
    assert!(marquees.iter().all(|p| p.tool == "rectMarquee") && crops.iter().all(|p| p.tool == "crop"), "{:?}", rows(&set));
    for (marquee, crop) in marquees.iter().zip(crops) {
        let (mw, mh, mu) = marquee_size(marquee);
        let (cw, ch, cu) = crop_size(crop);
        assert_eq!(mu, cu, "{} and {} share a unit", marquee.name, crop.name);
        assert!((mw - cw).abs() < 1e-6 && (mh - ch).abs() < 1e-6, "{} and {} share a size", marquee.name, crop.name);
        assert!(cw < ch, "{}: portrait", crop.name);
        let size = format!("{} x {} {cu}", cw.round(), ch.round());
        assert!(marquee.name.contains(&size) && crop.name.contains(&size), "{} and {} name their size", marquee.name, crop.name);
    }
}

#[test]
fn append_adds_the_set_after_the_defaults_which_keep_their_order() {
    let mut s = crate::session();
    let r = load(&mut s, "append");
    let (defaults, set) = (builtin(), print_size_set());
    assert_eq!(r["added"], set.len());
    let after = listed(&mut s, None);
    assert_eq!(after[..defaults.len()], rows(&defaults)[..], "the defaults keep their places");
    assert_eq!(after[defaults.len()..], rows(&set)[..], "the set follows the last row in set order");

    // Current Tool Only with the Crop tool: the default crop presets first, then the set's.
    let crop = |presets: &[ToolPreset]| rows(presets).into_iter().filter(|(_, t)| t == "crop").collect::<Vec<_>>();
    assert_eq!(listed(&mut s, Some("crop")), [crop(&defaults), crop(&set)].concat());
}

#[test]
fn a_set_appended_twice_keeps_every_row_through_a_restart() {
    let mut s = crate::session();
    load(&mut s, "append");
    load(&mut s, "append");
    let before = s.presets().tool_presets.clone();
    assert_eq!(before.len(), builtin().len() + 2 * print_size_set().len(), "the duplicates are kept");
    let set = print_size_set();
    assert_eq!(&before[builtin().len()..builtin().len() + set.len()], set.as_slice());
    assert_eq!(&before[builtin().len() + set.len()..], set.as_slice());

    let mut t = crate::session();
    t.load_prefs_json(&s.prefs_to_json()).unwrap();
    assert_eq!(t.presets().tool_presets, before, "a new session lists the same rows");
    let second = &before[before.len() - 1];
    let r = t.execute("tool.presets.select", json!({"preset": second.name, "occurrence": 1})).unwrap();
    assert_eq!(r["options"], second.options, "the second copy selects its own row");
}

#[test]
fn a_refused_load_leaves_the_list_unchanged() {
    let mut s = crate::session();
    let before = s.presets().tool_presets.clone();
    for p in [json!({"set": "nope", "mode": "append"}), json!({"set": "printSize", "mode": "merge"}), json!({"set": "printSize"}), json!({"mode": "replace"})] {
        assert!(s.execute("tool.presets.loadSet", p.clone()).is_err(), "{p}");
        assert_eq!(s.presets().tool_presets, before, "{p}");
    }

    // An append past the cap is refused as a whole.
    let room = print_size_set().len() - 1;
    let full: Vec<Value> = (0..MAX_PRESETS - room).map(|i| json!({"name": format!("P{i}"), "tool": "brush"})).collect();
    s.load_presets_json(json!({ "tool_presets": full }));
    let before = s.presets().tool_presets.clone();
    assert!(s.execute("tool.presets.loadSet", json!({"set": "printSize", "mode": "append"})).is_err());
    assert_eq!(s.presets().tool_presets, before);
}

#[test]
fn duplicate_rows_have_separate_actions_after_restart() {
    let mut s = crate::session();
    load(&mut s, "replace");
    load(&mut s, "append");
    let name = s.presets().tool_presets[0].name.clone();
    let second = print_size_set().len();
    s.presets_mut().tool_presets[second].options["toolOptions"]["marker"] = json!("second");
    let mut t = crate::session();
    t.load_prefs_json(&s.prefs_to_json()).unwrap();
    let r = t.execute("tool.presets.select", json!({"preset": name, "occurrence": 1})).unwrap();
    assert_eq!(r["options"]["toolOptions"]["marker"], "second");
    let first = t.presets().tool_presets[0].clone();
    t.execute("tool.presets.edit", json!({"action": "rename", "preset": name, "occurrence": 1, "name": "Renamed"})).unwrap();
    assert_eq!(t.presets().tool_presets[0], first);
    t.execute("tool.presets.edit", json!({"action": "delete", "preset": "Renamed", "occurrence": 0})).unwrap();
    assert_eq!(t.presets().tool_presets[0], first);
    let before = t.presets().tool_presets.clone();
    assert!(t.execute("tool.presets.edit", json!({"action": "delete", "preset": name, "occurrence": 99})).is_err());
    assert_eq!(t.presets().tool_presets, before);
}

#[test]
fn print_size_replace_keeps_authored_order_with_either_sort_setting() {
    for sorted in [false, true] {
        let mut s = crate::session();
        s.execute("tool.presets.sortByTool", json!({"on": sorted})).unwrap();
        load(&mut s, "replace");
        assert_eq!(s.presets().tool_presets, print_size_set());
        let mut restored = crate::session();
        restored.load_prefs_json(&s.prefs_to_json()).unwrap();
        assert_eq!(restored.presets().tool_presets, print_size_set());
        load(&mut s, "append");
        let set = print_size_set();
        assert_eq!(s.presets().tool_presets.len(), 2 * set.len());
        if sorted {
            let mut expected = [set.clone(), set].concat();
            crate::presets::tools::sort(&mut expected);
            assert_eq!(s.presets().tool_presets, expected);
        } else {
            assert_eq!(s.presets().tool_presets, [set.clone(), set].concat());
        }
    }
}

#[test]
fn deleting_occurrence_zero_removes_only_the_first_duplicate() {
    let mut s = crate::session();
    load(&mut s, "replace");
    load(&mut s, "append");
    let before = s.presets().tool_presets.clone();
    let name = before[0].name.clone();
    let r = s.execute("tool.presets.edit", json!({"action": "delete", "preset": name, "occurrence": 0})).unwrap();
    assert_eq!(r["deleted"], 1);
    assert_eq!(s.presets().tool_presets, before[1..]);
    assert!(s.presets().tool_presets.iter().any(|p| p.name == name));
}

#[test]
fn null_occurrence_preserves_legacy_delete_and_invalid_occurrence_is_atomic() {
    let mut s = crate::session();
    load(&mut s, "replace");
    load(&mut s, "append");
    let before = s.presets().tool_presets.clone();
    let name = before[0].name.clone();
    assert!(s.execute("tool.presets.edit", json!({"action": "delete", "preset": name, "occurrence": -1})).is_err());
    assert_eq!(s.presets().tool_presets, before);
    s.execute("tool.presets.edit", json!({"action": "delete", "preset": name, "occurrence": null})).unwrap();
    assert_eq!(s.presets().tool_presets, before[1..]);
}

#[test]
fn deleting_an_occurrence_rejects_named_groups_without_mutation() {
    let mut s = crate::session();
    load(&mut s, "replace");
    load(&mut s, "append");
    let before = s.presets().tool_presets.clone();
    let name = before[0].name.clone();
    for occurrence in [None, Some(0), Some(1)] {
        let mut params = json!({"action": "delete", "preset": name, "group": "Wrong group"});
        if let Some(occurrence) = occurrence {
            params["occurrence"] = json!(occurrence);
        }
        assert!(s.execute("tool.presets.edit", params).is_err());
        assert_eq!(s.presets().tool_presets, before);
    }
    s.execute("tool.presets.edit", json!({"action": "delete", "preset": name})).unwrap();
    assert_eq!(s.presets().tool_presets.len(), before.len() - 1);
    assert_eq!(s.presets().tool_presets.iter().filter(|p| p.name == name).count(), 1);
}
