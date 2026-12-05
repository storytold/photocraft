//! #19676: the frame task bar's stroke swatch, width and alignment go through `layer.frame.set`. A width outside
//! 0-288 px clamps to the nearest end with a warning naming the clamp, each committed change is one "Set Frame
//! Stroke" step, and a swatch preview that is cancelled back to the frame's stroke leaves no step.
use serde_json::{Value, json};

use crate::Session;

const STEP: &str = "Set Frame Stroke";

fn frame() -> (Session, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    let r = s.execute("layer.new.frame", json!({"x": 500, "y": 350, "width": 200, "height": 200})).unwrap();
    (s, r["layer"].as_u64().unwrap())
}

fn set(s: &mut Session, id: u64, stroke: Value, coalesce: Option<&str>) -> Value {
    let mut p = json!({"layer": id, "stroke": stroke, "historyName": STEP});
    if let Some(key) = coalesce {
        p["coalesce"] = json!(key);
    }
    s.execute("layer.frame.set", p).unwrap()
}

fn width(s: &Session, id: u64) -> Option<f32> {
    let l = s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap();
    l.frame.as_ref().unwrap().stroke.as_ref().map(|st| st.width)
}

fn entries(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries()
}

#[test]
fn a_width_outside_the_range_clamps_to_the_nearest_end_and_says_so() {
    let (mut s, id) = frame();
    let inside = set(&mut s, id, json!({"color": [0.0, 0.0, 1.0, 1.0], "width": 12.5}), None);
    assert_eq!(width(&s, id), Some(12.5), "decimals are kept");
    assert!(inside.get("warning").is_none(), "{inside}");

    let over = set(&mut s, id, json!({"width": 1000}), None);
    let top = width(&s, id).unwrap();
    assert!(top < 1000.0 && top > 12.5, "clamped below the asked width: {top}");
    assert!(over["warning"].as_str().is_some_and(|w| w.contains(&top.to_string())), "the warning names the width used: {over}");

    let under = set(&mut s, id, json!({"width": -3}), None);
    assert_eq!(width(&s, id), Some(0.0), "clamped up to the low end");
    assert!(under["warning"].is_string(), "{under}");
}

#[test]
fn each_committed_change_is_one_set_frame_stroke_step() {
    let (mut s, id) = frame();
    let before = entries(&s).len();
    set(&mut s, id, json!({"color": [1.0, 0.0, 0.0, 1.0], "width": 4}), None);
    set(&mut s, id, json!({"align": "outside"}), None);
    // A swatch previewed live and committed with Enter: one step for the whole gesture.
    for c in [[0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]] {
        set(&mut s, id, json!({"color": c}), Some("bar:paint:1"));
    }
    let after = entries(&s);
    assert_eq!(after.len(), before + 3, "{after:?}");
    assert!(after[before..].iter().all(|e| e == STEP), "{after:?}");
}

#[test]
fn a_cancelled_swatch_preview_leaves_the_stroke_and_no_step() {
    let (mut s, id) = frame();
    set(&mut s, id, json!({"color": [1.0, 0.0, 0.0, 1.0], "width": 4}), None);
    let stroke = |s: &Session| s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().frame.as_ref().unwrap().stroke.clone();
    let (was, steps) = (stroke(&s), entries(&s));
    // The preview, then Escape: the gesture lands back on the stroke it began from.
    set(&mut s, id, json!({"color": [0.0, 0.0, 1.0, 1.0]}), Some("bar:paint:2"));
    assert_ne!(stroke(&s), was, "the preview shows on the frame");
    set(&mut s, id, json!({"color": [1.0, 0.0, 0.0, 1.0]}), Some("bar:paint:2"));
    assert_eq!(stroke(&s), was);
    assert_eq!(entries(&s), steps, "no history step");
}
