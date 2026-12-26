//! #30785: Filter > Liquify is greyed in RGB 32-bit and Indexed Color documents, with a reason, and
//! refused from automation with and without strokes. Indexed Color was already refused for every
//! filter by #28801 (`session/execute.rs`); its case is kept here so it stays pinned. RGB 8/16-bit, CMYK 8-bit, Lab 8-bit and
//! Grayscale 8-bit stay live, as in the reference application. Modes and depths it was not
//! measured in keep their behaviour.

use serde_json::json;

use crate::Session;

const LIQUIFY: &str = "filter.liquify";

fn doc(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "mode": mode, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

fn indexed() -> Session {
    let mut s = doc("rgb", 8);
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    s
}

fn strokes() -> serde_json::Value {
    json!({"strokes": [{"tool": "forwardWarp", "size": 20, "points": [[20, 30], [40, 30]]}]})
}

fn assert_greyed_and_refused(name: &str, mut s: Session, word: &str) {
    assert!(!s.is_enabled(LIQUIFY), "{name}: menu entry enabled");
    for (what, params) in [("with strokes", strokes()), ("without strokes", json!({}))] {
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        let e = s.execute(LIQUIFY, params).unwrap_err().to_string();
        assert!(e.contains(word), "{name} {what}: {e}");
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before), "{name} {what}: document changed");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{name} {what}");
    }
}

#[test]
fn rgb_32_bit_is_greyed_and_refused_with_a_reason_and_leaves_the_document() {
    assert_greyed_and_refused("RGB 32-bit", doc("rgb", 32), "32-bit");
}

#[test]
fn indexed_color_is_greyed_and_refused_with_a_reason_and_leaves_the_document() {
    assert_greyed_and_refused("Indexed", indexed(), "Indexed");
}

#[test]
fn converting_to_16_bit_makes_liquify_available_again() {
    let mut s = doc("rgb", 32);
    assert!(!s.is_enabled(LIQUIFY));
    s.execute("image.mode.bits16", json!({})).unwrap();
    assert!(s.is_enabled(LIQUIFY));
    assert_eq!(s.execute(LIQUIFY, strokes()).unwrap()["changed"], true);
}

#[test]
fn measured_live_modes_stay_enabled_and_run() {
    for (name, mut s) in [
        ("RGB 8-bit", doc("rgb", 8)),
        ("RGB 16-bit", doc("rgb", 16)),
        ("CMYK 8-bit", doc("cmyk", 8)),
        ("Lab 8-bit", doc("lab", 8)),
        ("Gray 8-bit", doc("grayscale", 8)),
    ] {
        assert!(s.is_enabled(LIQUIFY), "{name}");
        s.execute(LIQUIFY, strokes()).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// Not measured in the reference application: today's behaviour is kept.
#[test]
fn unmeasured_modes_keep_their_behaviour() {
    for (name, s) in
        [("Gray 32-bit", doc("grayscale", 32)), ("CMYK 16-bit", doc("cmyk", 16)), ("Lab 16-bit", doc("lab", 16)), ("Gray 16-bit", doc("grayscale", 16))]
    {
        assert!(s.is_enabled(LIQUIFY), "{name}");
    }
}
