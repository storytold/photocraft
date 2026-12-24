//! #28459: `paint.artHistoryBrush` measures Tolerance from the document mode's own white as well.

use super::*;
use serde_json::json;

/// Row 1 of a new 8-bit document holds `source`, the layer now holds `current` (native colour channels).
fn filled(mode: &str, source: &[f32], current: &[f32]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32, "depth": 8, "mode": mode, "background": "white"})).unwrap();
    for px in [source, current] {
        s.edit("setup", |doc, active| {
            let b = doc.bounds();
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let mut one = px.to_vec();
            one.resize(surf.format().channels(), 1.0);
            surf.write_region(b, &one.repeat((b.width() * b.height()) as usize));
            Ok(())
        })
        .unwrap();
    }
    s
}

/// Whether a click starts a stroke, seen in the pixels.
fn starts(s: &mut Session, tolerance: u32, extra: Value) -> bool {
    let read = |s: &Session| {
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(d.doc.bounds())
    };
    let before = read(s);
    let mut p = json!({"points": [[24, 16]], "size": 12, "hardness": 100, "area": 0, "style": "dab", "state": 1, "tolerance": tolerance});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    s.execute(CMD, p).unwrap();
    read(s) != before
}

#[test]
fn each_mode_uses_its_own_white() {
    let ink = |k: f32| vec![1.0 - k / 100.0];
    let cmyk = |v: f32| vec![v / 100.0; 4];
    let lab = |l: f32, a: f32, b: f32| vec![l / 100.0, (a + 128.0) / 255.0, (b + 128.0) / 255.0];
    let rgb = |v: f32| vec![v / 255.0; 3];
    for (mode, source, current, tolerance, paints) in [
        ("rgb", rgb(128.0), rgb(153.0), 70, true),
        ("rgb", rgb(128.0), rgb(148.0), 70, false),
        // Grayscale, source 50 % ink.
        ("gray", ink(50.0), ink(10.0), 60, true),
        ("gray", ink(50.0), ink(59.0), 60, true),
        ("gray", ink(50.0), ink(62.0), 60, false),
        ("gray", ink(50.0), ink(100.0), 60, false),
        // Four equal inks lie twice as far from no ink as one: 60 and 80 %.
        ("cmyk", cmyk(50.0), cmyk(30.0), 70, true),
        ("cmyk", cmyk(50.0), cmyk(40.0), 70, false),
        ("cmyk", cmyk(50.0), cmyk(70.0), 70, false),
        // L 30 and 50 % from white, both near the source.
        ("lab", lab(50.0, 20.0, -20.0), lab(70.0, 0.0, 0.0), 60, true),
        ("lab", lab(50.0, 20.0, -20.0), lab(30.0, 0.0, 0.0), 60, false),
    ] {
        let mut s = filled(mode, &source, &current);
        assert_eq!(starts(&mut s, tolerance, json!({})), paints, "{mode} {source:?} {current:?} at {tolerance}");
    }
}

#[test]
fn a_stroke_on_some_colour_channels_compares_with_the_source_alone() {
    let (source, current) = ([128.0 / 255.0; 3], [200.0 / 255.0; 3]);
    assert!(starts(&mut filled("rgb", &source, &current), 70, json!({})));
    for (colors, paints) in [(json!([0]), false), (json!([0, 1]), false), (json!([0, 1, 2]), true)] {
        let extra = json!({"target": {"colors": colors}});
        assert_eq!(starts(&mut filled("rgb", &source, &current), 70, extra.clone()), paints, "{extra}");
    }
}
