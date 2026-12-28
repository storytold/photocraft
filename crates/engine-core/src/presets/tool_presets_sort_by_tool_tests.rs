//! #17819: Tool Presets › Sort by Tool sorts the list by tool, then by name, keeps later presets in
//! their sorted place while it is on, and is saved with the presets.

use serde_json::json;

use crate::Session;
use crate::presets::PresetsExt;

fn names(s: &Session) -> Vec<String> {
    s.presets().tool_presets.iter().map(|p| p.name.clone()).collect()
}

fn at(s: &Session, name: &str) -> usize {
    names(s).iter().position(|n| n == name).unwrap_or_else(|| panic!("no preset {name:?} in {:?}", names(s)))
}

/// The built-in set's names, in its own order or sorted by tool.
fn builtin_names(sorted: bool) -> Vec<String> {
    let mut presets = super::builtin();
    if sorted {
        super::sort(&mut presets);
    }
    presets.into_iter().map(|p| p.name).collect()
}

fn add(s: &mut Session, name: &str, tool: &str) {
    s.execute("tool.presets.new", json!({"name": name, "tool": tool, "options": {}})).unwrap();
}

/// Presets of tools whose measured order differs from the toolbar's, added out of order.
fn session() -> Session {
    let mut s = crate::session();
    s.presets_mut().tool_presets.clear();
    add(&mut s, "Soft Round", "brush");
    add(&mut s, "Hard Round", "brush");
    add(&mut s, "Soft Eraser", "eraser");
    add(&mut s, "Sunset", "gradient");
    add(&mut s, "Stamp Edge", "rectangle");
    add(&mut s, "Coupon with Halftone Fill", "rectangle");
    add(&mut s, "Square Marquee", "rectMarquee");
    add(&mut s, "Patch Heal", "healing");
    s
}

#[test]
fn sort_by_tool_orders_by_the_measured_tool_order_then_by_name() {
    let mut s = session();
    assert!(at(&s, "Stamp Edge") < at(&s, "Coupon with Halftone Fill"), "unsorted, presets stay in the order they were added");

    let r = s.execute("tool.presets.sortByTool", json!({})).unwrap();
    assert_eq!(r["on"], true);
    // Healing Brush, Rectangular Marquee, Rectangle, Gradient, Brush: the reference's order, not the toolbar's.
    assert!(at(&s, "Patch Heal") < at(&s, "Square Marquee"));
    assert!(at(&s, "Square Marquee") < at(&s, "Coupon with Halftone Fill"));
    assert!(at(&s, "Stamp Edge") < at(&s, "Sunset"));
    assert!(at(&s, "Sunset") < at(&s, "Hard Round"));
    // By name within a tool: the two Rectangle presets swap.
    assert!(at(&s, "Coupon with Halftone Fill") < at(&s, "Stamp Edge"));
    assert!(at(&s, "Hard Round") < at(&s, "Soft Round"));
    // Tools the reference was not measured with follow the measured ones.
    assert!(at(&s, "Soft Round") < at(&s, "Soft Eraser"));
    assert_eq!(s.execute("tool.presets.list", json!({})).unwrap()["sortByTool"], true);
}

#[test]
fn while_on_later_presets_go_to_their_sorted_place_and_off_keeps_the_order() {
    let mut s = session();
    s.execute("tool.presets.sortByTool", json!({"on": true})).unwrap();
    add(&mut s, "Banner", "rectangle");
    assert!(at(&s, "Square Marquee") < at(&s, "Banner"));
    assert!(at(&s, "Banner") < at(&s, "Coupon with Halftone Fill"));

    let r = s.execute("tool.presets.sortByTool", json!({})).unwrap();
    assert_eq!(r["on"], false);
    let sorted = names(&s);
    add(&mut s, "Airbrush", "brush");
    let after = names(&s);
    assert_eq!(after[..sorted.len()], sorted[..], "turning it off keeps the current order");
    assert_eq!(after.last().map(String::as_str), Some("Airbrush"), "and later presets go to the end again");
}

#[test]
fn imported_presets_go_to_their_sorted_place_while_on() {
    let mut source = crate::session();
    add(&mut source, "Imported Marquee", "rectMarquee");
    let exported = source.execute("edit.presets.exportImportPresets", json!({"action": "export", "kinds": ["tools"]})).unwrap();

    let mut s = session();
    s.execute("tool.presets.sortByTool", json!({"on": true})).unwrap();
    s.execute("edit.presets.exportImportPresets", json!({"action": "import", "data": exported["data"]})).unwrap();
    assert!(at(&s, "Patch Heal") < at(&s, "Imported Marquee"));
    assert!(at(&s, "Imported Marquee") < at(&s, "Square Marquee"));
}

#[test]
fn the_toggle_is_saved_with_the_presets() {
    let mut s = session();
    s.execute("tool.presets.sortByTool", json!({"on": true})).unwrap();
    let saved = s.presets().to_json(&s);

    let mut restored = crate::session();
    restored.load_presets_json(saved);
    assert_eq!(names(&restored), names(&s));
    add(&mut restored, "Banner", "rectangle");
    assert!(at(&restored, "Banner") < at(&restored, "Coupon with Halftone Fill"), "restored on, a new preset is still sorted in");
}

/// Tools the reference was not measured with follow in toolbar order, the Selection Brush
/// included: Selection Brush, Quick Selection, Spot Healing, then Eraser.
#[test]
fn unmeasured_tools_follow_in_toolbar_order() {
    let mut s = session();
    add(&mut s, "Eraser Edge", "eraser");
    add(&mut s, "Spot 20 px", "spotHealing");
    add(&mut s, "Quick 10 px", "quickSelection");
    add(&mut s, "Brush Select", "selectionBrush");
    s.execute("tool.presets.sortByTool", json!({"on": true})).unwrap();
    assert!(at(&s, "Soft Round") < at(&s, "Brush Select"), "after the measured tools");
    assert!(at(&s, "Brush Select") < at(&s, "Quick 10 px"));
    assert!(at(&s, "Quick 10 px") < at(&s, "Spot 20 px"));
    assert!(at(&s, "Spot 20 px") < at(&s, "Eraser Edge"));
}

#[test]
fn rename_with_sort_off_reorders_only_the_adjacent_run_and_survives_reload() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let history = s.active().unwrap().history.past_len();
    s.presets_mut().tool_presets.clear();
    for (name, tool) in [("Z", "crop"), ("B", "brush"), ("C", "brush"), ("D", "eraser"), ("A", "brush")] {
        add(&mut s, name, tool);
    }
    for (from, to, expected) in [("B", "E", ["Z", "C", "E", "D", "A"]), ("E", "b", ["Z", "b", "C", "D", "A"]), ("D", "F", ["Z", "b", "C", "F", "A"])] {
        s.execute("tool.presets.edit", json!({"action": "rename", "preset": from, "name": to})).unwrap();
        assert_eq!(names(&s), expected);
    }
    assert_eq!(s.active().unwrap().history.past_len(), history);
    let mut restored = crate::session();
    restored.load_presets_json(s.presets().to_json(&s));
    let list = restored.execute("tool.presets.list", json!({})).unwrap();
    assert_eq!(list["sortByTool"], false);
    assert_eq!(list["presets"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect::<Vec<_>>(), names(&s));
}

/// Neighbours the user left out of alphabetical order stay as they are when another preset is renamed.
#[test]
fn rename_with_sort_off_moves_only_the_renamed_preset() {
    let mut s = crate::session();
    s.presets_mut().tool_presets.clear();
    for name in ["C", "A", "B"] {
        add(&mut s, name, "brush");
    }
    for (from, to, expected) in [("A", "A", ["C", "A", "B"]), ("B", "D", ["C", "A", "D"]), ("D", "B", ["B", "C", "A"])] {
        s.execute("tool.presets.edit", json!({"action": "rename", "preset": from, "name": to})).unwrap();
        assert_eq!(names(&s), expected, "{from} renamed {to}");
    }
}

/// A preset renamed while the sort is on moves to its sorted place.
#[test]
fn a_renamed_preset_takes_its_sorted_place_while_on() {
    let mut s = session();
    s.execute("tool.presets.sortByTool", json!({"on": true})).unwrap();
    s.execute("tool.presets.edit", json!({"action": "rename", "preset": "Hard Round", "name": "Zulu"})).unwrap();
    assert!(at(&s, "Soft Round") < at(&s, "Zulu"), "{:?}", names(&s));
}

/// A settings file can leave the list out (the built-in set) and still say the sort is on: the
/// built-in set then comes back sorted, not in its own order.
#[test]
fn a_saved_sort_without_its_list_sorts_the_built_in_set() {
    let mut s = crate::session();
    assert_eq!(names(&s), builtin_names(false), "the built-in set's own order");
    s.load_saved_presets_json(json!({"tool_presets_sorted": true}));
    assert_ne!(names(&s), builtin_names(false), "the order changed, so sort did something");
    assert_eq!(names(&s), builtin_names(true));
}

/// A settings file with no presets at all restores the built-in set: with the sort already on in
/// the session, that set comes back sorted too.
#[test]
fn a_settings_file_without_presets_sorts_the_built_in_set_while_on() {
    let mut s = crate::session();
    s.execute("tool.presets.sortByTool", json!({"on": true})).unwrap();
    s.load_saved_presets_json(serde_json::Value::Null);
    assert_eq!(s.execute("tool.presets.list", json!({})).unwrap()["sortByTool"], true);
    assert_ne!(names(&s), builtin_names(false), "the order changed, so sort did something");
    assert_eq!(names(&s), builtin_names(true));
}

#[test]
fn an_unordered_legacy_saved_list_still_sorts_on_restore() {
    let mut s = crate::session();
    s.execute("tool.presets.sortByTool", json!({"on": true})).unwrap();
    let mut saved = s.presets().to_json(&s);
    let rows = saved["tool_presets"].as_array_mut().expect("saved tool presets");
    rows.reverse();
    let mut restored = crate::session();
    restored.load_presets_json(saved);
    assert_eq!(names(&restored), names(&s));
}
