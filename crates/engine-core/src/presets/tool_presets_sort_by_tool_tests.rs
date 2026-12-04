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
