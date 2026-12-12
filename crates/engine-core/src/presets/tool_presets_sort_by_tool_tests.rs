//! #17819: Tool Presets › Sort by Tool sorts the list by a fixed tool order, then by name, keeps
//! presets added while it is on in sorted place, and is saved with the presets.

use serde_json::{Value, json};

use crate::Session;
use crate::prefs::SavedPrefsExt;

/// The tool order the reference application's Sort by Tool produced.
const REFERENCE_ORDER: &[&str] = &[
    "healing",
    "rectMarquee",
    "magneticLasso",
    "crop",
    "paintBucket",
    "pen",
    "type",
    "verticalType",
    "rectangle",
    "ellipseShape",
    "polygon",
    "line",
    "customShape",
    "gradient",
    "brush",
    "backgroundEraser",
];

/// The listed presets as (name, tool), with the Sort by Tool flag.
fn listed(s: &mut Session) -> (Vec<(String, String)>, bool) {
    let r = s.execute("tool.presets.list", json!({})).unwrap();
    let presets = r["presets"].as_array().unwrap().iter().map(|p| (p["name"].as_str().unwrap().to_string(), p["tool"].as_str().unwrap().to_string())).collect();
    (presets, r["sortByTool"].as_bool().unwrap())
}

fn names(s: &mut Session) -> Vec<String> {
    listed(s).0.into_iter().map(|(name, _)| name).collect()
}

fn new(s: &mut Session, name: &str, tool: &str) {
    s.execute("tool.presets.new", json!({"name": name, "tool": tool, "options": {}})).unwrap();
}

fn sort(s: &mut Session, on: bool) -> Value {
    s.execute("tool.presets.sortByTool", json!({ "on": on })).unwrap()
}

fn position(list: &[String], name: &str) -> usize {
    list.iter().position(|n| n == name).unwrap_or_else(|| panic!("{name} is not listed: {list:?}"))
}

/// The list is in sorted place: sorting it again moves nothing.
fn assert_in_sorted_place(s: &mut Session, when: &str) {
    let before = names(s);
    sort(s, true);
    assert_eq!(names(s), before, "{when}: the list was not in sorted place");
}

#[test]
fn sorting_orders_tools_by_the_reference_order_then_names() {
    let mut s = crate::session();
    new(&mut s, "Marquee Mine", "rectMarquee");
    new(&mut s, "Brush Mine", "brush");
    new(&mut s, "Stamp Edge", "rectangle");
    new(&mut s, "Coupon with Halftone Fill", "rectangle");
    let before = names(&mut s);
    assert!(position(&before, "Stamp Edge") < position(&before, "Coupon with Halftone Fill"), "new presets are appended while sorting is off");

    let r = sort(&mut s, true);
    assert_eq!(r["on"], true);
    let (presets, flag) = listed(&mut s);
    assert!(flag, "tool.presets.list reports the check mark");
    assert_eq!(presets.len(), before.len(), "sorting keeps every preset");

    // Each tool's presets are together, the tools in the reference order.
    let mut tools: Vec<&str> = Vec::new();
    for (_, tool) in &presets {
        if tools.last() != Some(&tool.as_str()) {
            assert!(!tools.contains(&tool.as_str()), "{tool}'s presets are split: {presets:?}");
            tools.push(tool);
        }
    }
    assert_eq!(tools, REFERENCE_ORDER, "the tool order");
    // Within a tool, names go alphabetically.
    for pair in presets.windows(2) {
        if pair[0].1 == pair[1].1 {
            assert!(pair[0].0.to_lowercase() <= pair[1].0.to_lowercase(), "{pair:?} out of name order");
        }
    }
    let list = names(&mut s);
    assert!(position(&list, "Coupon with Halftone Fill") < position(&list, "Stamp Edge"));
}

#[test]
fn tools_outside_the_reference_order_follow_it_in_toolbar_order() {
    let mut s = crate::session();
    new(&mut s, "Unknown Mine", "someFutureTool");
    new(&mut s, "Smudge Mine", "smudge");
    new(&mut s, "Eraser Mine", "eraser");
    new(&mut s, "Move Mine", "move");
    sort(&mut s, true);
    let (presets, _) = listed(&mut s);
    let list = names(&mut s);
    let last_listed = presets.iter().rposition(|(_, tool)| REFERENCE_ORDER.contains(&tool.as_str())).unwrap();
    assert!(last_listed < position(&list, "Move Mine"), "unlisted tools come after every listed one: {list:?}");
    assert!(position(&list, "Move Mine") < position(&list, "Eraser Mine"));
    assert!(position(&list, "Eraser Mine") < position(&list, "Smudge Mine"));
    assert!(position(&list, "Smudge Mine") < position(&list, "Unknown Mine"), "a tool the toolbar doesn't have goes last");
}

#[test]
fn turning_sorting_off_keeps_the_order_and_appends_again() {
    let mut s = crate::session();
    new(&mut s, "Zigzag", "healing");
    sort(&mut s, true);
    let sorted = names(&mut s);
    let r = s.execute("tool.presets.sortByTool", json!({})).unwrap();
    assert_eq!(r["on"], false, "no params toggles");
    let (_, flag) = listed(&mut s);
    assert!(!flag);
    assert_eq!(names(&mut s), sorted, "turning it off keeps the current order");
    new(&mut s, "Aardvark", "healing");
    assert_eq!(names(&mut s).last().map(String::as_str), Some("Aardvark"), "with sorting off a new preset is appended");
    let r = s.execute("tool.presets.sortByTool", json!({})).unwrap();
    assert_eq!(r["on"], true, "no params toggles back on");
    assert!(s.execute("tool.presets.sortByTool", json!({"on": "yes"})).is_err(), "`on` must be a bool");
    assert!(listed(&mut s).1, "a refused call leaves the flag alone");
}

#[test]
fn new_presets_go_to_their_sorted_place_while_sorting_is_on() {
    let mut s = crate::session();
    sort(&mut s, true);
    let before = names(&mut s);
    new(&mut s, "Caption 9 pt", "type");
    new(&mut s, "Brush Mine", "brush");
    new(&mut s, "AAA Move", "move");
    let list = names(&mut s);
    assert_eq!(list.len(), before.len() + 3);
    assert!(position(&list, "Caption 9 pt") < position(&list, "Heading 36 pt"), "between its tool's presets: {list:?}");
    assert!(position(&list, "Body Text 12 pt") < position(&list, "Caption 9 pt"));
    assert_ne!(list.last().map(String::as_str), Some("Brush Mine"), "not appended");
    assert_in_sorted_place(&mut s, "after New");
}

#[test]
fn imported_and_migrated_presets_go_to_their_sorted_place_while_sorting_is_on() {
    let mut source = crate::session();
    new(&mut source, "Imported Heal", "healing");
    new(&mut source, "Imported Crop", "crop");
    let exported = source.execute("edit.presets.exportImportPresets", json!({"action": "export", "kinds": ["tools"]})).unwrap();

    let mut s = crate::session();
    sort(&mut s, true);
    s.execute("edit.presets.exportImportPresets", json!({"action": "import", "kinds": ["tools"], "data": exported["data"]})).unwrap();
    let list = names(&mut s);
    assert!(position(&list, "Imported Heal") < position(&list, "Imported Crop"));
    assert_ne!(list.last().map(String::as_str), Some("Imported Crop"), "not appended");
    assert_in_sorted_place(&mut s, "after Import");

    let file = std::env::temp_dir().join(format!("pc-sort-by-tool-migrate-{}.json", std::process::id()));
    let data = json!({"tool_presets": [
        {"name": "Migrated Pen", "tool": "pen", "options": {}},
        {"name": "Migrated Heal", "tool": "healing", "options": {}},
    ]});
    std::fs::write(&file, serde_json::to_string(&data).unwrap()).unwrap();
    let r = s.execute("edit.presets.migratePresets", json!({"path": file.to_string_lossy()}));
    let _ = std::fs::remove_file(&file);
    assert_eq!(r.unwrap()["added"]["toolPresets"], 2);
    let list = names(&mut s);
    assert!(position(&list, "Migrated Heal") < position(&list, "Migrated Pen"));
    assert_in_sorted_place(&mut s, "after Migrate Presets");
}

#[test]
fn the_check_mark_is_saved_with_the_presets() {
    let mut s = crate::session();
    sort(&mut s, true);
    let mut restored = crate::session();
    restored.load_prefs_json(&s.prefs_to_json()).unwrap();
    assert!(listed(&mut restored).1, "preferences document");
    let mut from_file = crate::session();
    from_file.set_saved_prefs(s.saved_prefs());
    assert!(listed(&mut from_file).1, "settings file");
    new(&mut from_file, "Caption 9 pt", "type");
    assert_in_sorted_place(&mut from_file, "after a restart");

    // A file saved with it off turns it off in a session that had it on.
    sort(&mut s, false);
    from_file.set_saved_prefs(s.saved_prefs());
    assert!(!listed(&mut from_file).1);
}
