//! #32371: Filter > Vanishing Point is greyed in RGB 32-bit, CMYK 8-bit, Lab 8-bit and Indexed
//! Color documents, and stays live in RGB 8/16-bit and Grayscale 8-bit, as in the reference
//! application. Modes and depths it was not measured in keep their behaviour.

use serde_json::json;

use crate::Session;

const VP: &str = "filter.vanishingPoint";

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

fn run(s: &mut Session) -> Result<serde_json::Value, String> {
    let planes = json!([{"corners": [[10, 10], [50, 10], [50, 50], [10, 50]]}]);
    s.execute(VP, json!({"planes": planes})).map_err(|e| e.to_string())
}

#[test]
fn refused_modes_are_greyed_and_refused_with_a_reason_and_leave_the_document() {
    let cases: [(&str, Session, &str); 4] = [
        ("RGB 32-bit", doc("rgb", 32), "32-bit"),
        ("CMYK 8-bit", doc("cmyk", 8), "CMYK"),
        ("Lab 8-bit", doc("lab", 8), "Lab"),
        ("Indexed", indexed(), "Indexed"),
    ];
    for (name, mut s, word) in cases {
        assert!(!s.is_enabled(VP), "{name}: menu entry enabled");
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        let e = run(&mut s).unwrap_err();
        assert!(e.contains(word), "{name}: {e}");
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before), "{name}: document changed");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{name}");
    }
}

#[test]
fn measured_live_modes_stay_enabled_and_run() {
    for (name, mut s) in [("RGB 8-bit", doc("rgb", 8)), ("RGB 16-bit", doc("rgb", 16)), ("Gray 8-bit", doc("grayscale", 8))] {
        assert!(s.is_enabled(VP), "{name}");
        run(&mut s).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// Not measured in the reference application: today's behaviour is kept.
#[test]
fn unmeasured_modes_keep_their_behaviour() {
    for (name, s) in
        [("CMYK 16-bit", doc("cmyk", 16)), ("Lab 16-bit", doc("lab", 16)), ("Gray 16-bit", doc("grayscale", 16)), ("Gray 32-bit", doc("grayscale", 32))]
    {
        assert!(s.is_enabled(VP), "{name}");
    }
}

/// The image staged for the next call is dropped with a call refused before the command runs, so a
/// later paste on another document reads the clipboard, not the stale image.
#[test]
fn a_refused_call_leaves_no_staged_paste_image() {
    let mut s = doc("rgb", 32);
    s.vanishing_paste = Some(photocraft_raster::Surface::new(s.active().unwrap().doc.pixel_format()));
    assert!(run(&mut s).is_err());
    assert!(s.vanishing_paste.is_none(), "the refused call left its image staged");
}
