//! #26952: Color Range is not available in Bitmap mode; running it there changes nothing.

use super::*;

const COLOR_RANGE: &str = "select.colorRange";

const ENTRIES: [&str; 12] =
    ["sampledColors", "reds", "yellows", "greens", "cyans", "blues", "magentas", "highlights", "midtones", "shadows", "skinTones", "outOfGamut"];

/// A white document in `mode` with a rectangle selected.
fn document(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 4, "height": 4})).unwrap();
    s
}

fn bitmap() -> Session {
    document("bitmap", 1)
}

#[test]
fn a_bitmap_document_greys_color_range_and_the_reason_names_the_mode() {
    let s = bitmap();
    let reason = s.disabled_reason(COLOR_RANGE);
    assert!(reason.as_deref().is_some_and(|r| r.contains("Bitmap mode")), "{reason:?}");
}

#[test]
fn every_select_entry_is_refused_in_bitmap_mode_and_changes_nothing() {
    let mut s = bitmap();
    let (before, history) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.entries());
    for entry in ENTRIES {
        let result = s.execute(COLOR_RANGE, json!({"select": entry, "color": "#ffffff"}));
        assert!(result.as_ref().is_err_and(|e| e.to_string().contains("Bitmap mode")), "{entry}: {result:?}");
        assert_eq!(*s.active().unwrap().doc, *before, "{entry}: the selection stays");
        assert_eq!(s.active().unwrap().history.entries(), history, "{entry}: no history state");
    }
}

#[test]
fn converting_a_bitmap_to_grayscale_makes_color_range_available_again() {
    let mut s = bitmap();
    s.execute("image.mode.grayscale", json!({})).unwrap();
    assert_eq!(s.disabled_reason(COLOR_RANGE), None);
    s.execute(COLOR_RANGE, json!({"select": "highlights"})).unwrap();
}

#[test]
fn other_modes_keep_color_range_and_no_document_keeps_it_greyed() {
    assert!(crate::session().disabled_reason(COLOR_RANGE).is_some(), "no document open");
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("grayscale", 8), ("cmyk", 8), ("lab", 8)] {
        assert_eq!(document(mode, depth).disabled_reason(COLOR_RANGE), None, "{mode} {depth}");
    }
    let mut indexed = document("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    assert_eq!(indexed.disabled_reason(COLOR_RANGE), None, "indexed");
}
