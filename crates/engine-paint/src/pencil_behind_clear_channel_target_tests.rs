//! #28569: Behind and Clear paint as Normal on an alpha channel and in the Quick Mask, which hold
//! no transparency; an RGB/32 pixel layer keeps both modes.

use crate::Session;
use crate::brush_cmds::{LiveStroke, LiveStrokeExt};
use serde_json::{Value, json};

/// A document with a white alpha channel (or an all-white Quick Mask), foreground and background
/// at two different greys.
fn session(depth: u32, target: &Value) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 32, "depth": depth, "background": "white"})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    if target == "quickMask" {
        s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    } else {
        s.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
    }
    s.tools.foreground = [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0];
    s.tools.background = [64.0 / 255.0, 64.0 / 255.0, 64.0 / 255.0, 1.0];
    s
}

fn params(target: &Value, opacity: f64) -> Value {
    json!({"target": target, "points": [[8.0, 16.0, 1.0], [64.0, 16.0, 1.0]], "size": 9, "hardness": 1, "opacity": opacity, "seed": 3})
}

/// The stroked channel's level (0..255) in the middle of the stroke.
fn level(s: &Session) -> i32 {
    let doc = &s.active().unwrap().doc;
    let surface = &doc.quick_mask.as_ref().or(doc.channels.first()).unwrap().surface;
    (surface.sample_channel(32, 16, 0) * 255.0).round() as i32
}

fn stroke(s: &mut Session, p: Value, live: bool) -> i32 {
    if live {
        let stroke = LiveStroke::begin_with(s, "paint.pencil", &p).unwrap();
        s.offer_live_stroke(stroke).unwrap();
    }
    s.execute("paint.pencil", p).unwrap();
    level(s)
}

#[test]
fn behind_and_clear_equal_a_normal_stroke_on_a_channel() {
    for target in [json!({"channel": 0}), json!("quickMask")] {
        for (opacity, reference) in [(1.0, 128), (0.5, 191)] {
            let normal = stroke(&mut session(8, &target), params(&target, opacity), false);
            assert!((normal - reference).abs() <= 1, "{target} at {opacity}: {normal}, reference {reference}");
            for mode in ["behind", "clear"] {
                for live in [false, true] {
                    let mut p = params(&target, opacity);
                    p["mode"] = json!(mode);
                    assert_eq!(stroke(&mut session(8, &target), p, live), normal, "{mode} on {target} at {opacity}, live {live}");
                }
            }
            // A stored Behind is still there for the next pixel layer.
            let mut s = session(8, &target);
            s.execute("tools.setBrush", json!({"behind": true})).unwrap();
            assert_eq!(stroke(&mut s, params(&target, opacity), false), normal, "stored Behind on {target} at {opacity}");
            assert!(s.tools.brush.behind);
        }
    }
}

#[test]
fn an_rgb32_pixel_layer_keeps_behind_and_clear() {
    for (mode, over_nothing, over_white) in [("behind", 1.0, 1.0), ("clear", 0.0, 0.0)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 80, "height": 32, "depth": 32, "background": "white"})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 40, "y": 0, "width": 40, "height": 32})).unwrap();
        s.execute("edit.fill", json!({"contents": "white"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.tools.foreground = [0.0, 0.0, 0.0, 1.0];
        let mut p = params(&Value::Null, 1.0);
        p["mode"] = json!(mode);
        s.execute("paint.pencil", p).unwrap();
        let st = s.active().unwrap();
        let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        assert_eq!(surface.rgba(20, 16)[3], over_nothing, "{mode} over nothing");
        // Behind leaves the white alone and Clear takes it away: neither paints the black.
        assert_eq!([surface.rgba(56, 16)[0], surface.rgba(56, 16)[3]], [1.0, over_white], "{mode} over white");
    }
}
