//! Hue, Saturation, Color and Luminosity strokes in 8-bit Lab and CMYK documents, against the
//! reference application's measured pairs (Style Dab, Area 0, Tolerance 0, value at the stroke
//! centre; #18330).

use super::*;

/// Fill the layer with one native pixel (colour channels, then opaque), as a new history row. The
/// Lab source is 54, 81, 69: the value the reference application's Normal stroke reads back.
fn fill_native(s: &mut Session, px: &[f32]) {
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let ch = surf.format().channels();
        let mut one = px.to_vec();
        one.resize(ch, 1.0);
        let data: Vec<f32> = (0..b.width() * b.height()).flat_map(|_| one.iter().copied()).collect();
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
}

fn centre(s: &Session, n: usize) -> Vec<f32> {
    let d = s.active().unwrap();
    let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    let ch = surf.format().channels();
    let w = d.doc.bounds().width() as usize;
    let all = surf.read_region(d.doc.bounds());
    let i = (16 * w + 24) * ch;
    all[i..i + n].to_vec()
}

fn dab(s: &mut Session, mode: &str) -> Result<Value> {
    let p = json!({"points": [[24, 16]], "size": 12, "hardness": 100, "area": 0, "tolerance": 0, "style": "dab", "state": 1, "mode": mode});
    s.execute(CMD, p)
}

fn lab_to_native(l: f32, a: f32, b: f32) -> [f32; 3] {
    [l / 100.0, (a + 128.0) / 255.0, (b + 128.0) / 255.0]
}

fn lab_session(source: [f32; 3], base: [f32; 3]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32, "depth": 8, "mode": "lab", "background": "white"})).unwrap();
    fill_native(&mut s, &lab_to_native(source[0], source[1], source[2]));
    fill_native(&mut s, &lab_to_native(base[0], base[1], base[2]));
    s
}

fn cmyk_session(source: [f32; 4], base: [f32; 4]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32, "depth": 8, "mode": "cmyk", "background": "white"})).unwrap();
    fill_native(&mut s, &source.map(|v| v / 100.0));
    fill_native(&mut s, &base.map(|v| v / 100.0));
    s
}

#[test]
fn lab_modes_meet_the_measured_pairs() {
    // (source, base, [(mode, expected L, a, b)])
    type Row<'a> = (&'a str, [f32; 3]);
    let cases: [([f32; 3], [f32; 3], [Row; 5]); 2] = [
        (
            [81.0, 0.0, 0.0],
            [25.0, 0.0, 0.0],
            [
                ("normal", [80.0, 0.0, 0.0]),
                ("hue", [25.0, 0.0, 0.0]),
                ("saturation", [25.0, 0.0, 0.0]),
                ("color", [25.0, 0.0, 0.0]),
                ("luminosity", [80.0, 0.0, 0.0]),
            ],
        ),
        (
            [54.0, 81.0, 69.0],
            [29.0, 68.0, -112.0],
            [
                ("normal", [54.0, 81.0, 69.0]),
                ("hue", [29.0, 112.0, 94.0]),
                ("saturation", [29.0, 49.0, -80.0]),
                ("color", [29.0, 81.0, 69.0]),
                ("luminosity", [54.0, 68.0, -112.0]),
            ],
        ),
    ];
    for (source, base, rows) in cases {
        for (mode, want) in rows {
            let mut s = lab_session(source, base);
            dab(&mut s, mode).unwrap();
            let got = centre(&s, 3);
            let got = [got[0] * 100.0, got[1] * 255.0 - 128.0, got[2] * 255.0 - 128.0];
            for c in 0..3 {
                assert!((got[c] - want[c]).abs() <= 2.0, "{mode} base {base:?} source {source:?}: got {got:?}, want {want:?}");
            }
        }
    }
}

#[test]
fn cmyk_modes_meet_the_measured_pairs() {
    type Row<'a> = (&'a str, [f32; 4]);
    let cases: [([f32; 4], [f32; 4], [Row; 5]); 2] = [
        (
            [22.0, 16.0, 17.0, 0.0],
            [68.0, 62.0, 60.0, 50.0],
            [
                ("normal", [22.0, 17.0, 17.0, 0.0]),
                ("hue", [69.0, 61.0, 62.0, 50.0]),
                ("saturation", [66.0, 62.0, 62.0, 50.0]),
                ("color", [67.0, 62.0, 62.0, 50.0]),
                ("luminosity", [23.0, 16.0, 15.0, 0.0]),
            ],
        ),
        (
            [0.0, 99.0, 100.0, 0.0],
            [88.0, 77.0, 0.0, 0.0],
            [
                ("normal", [1.0, 99.0, 99.0, 0.0]),
                ("hue", [11.0, 98.0, 98.0, 0.0]),
                ("saturation", [88.0, 76.0, 0.0, 0.0]),
                ("color", [9.0, 99.0, 99.0, 0.0]),
                ("luminosity", [85.0, 74.0, 0.0, 0.0]),
            ],
        ),
    ];
    for (source, base, rows) in cases {
        for (mode, want) in rows {
            let mut s = cmyk_session(source, base);
            dab(&mut s, mode).unwrap();
            let got = centre(&s, 4);
            for c in 0..4 {
                assert!((got[c] * 100.0 - want[c]).abs() <= 2.0, "{mode} base {base:?} source {source:?}: got {got:?}, want {want:?}");
            }
        }
    }
}

/// Modes the issue did not measure keep today's behaviour: refused outside Lab and CMYK.
#[test]
fn rgb_documents_still_refuse_the_blend_modes() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32, "depth": 8, "mode": "rgb"})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    for mode in ["hue", "saturation", "color", "luminosity", "multiply"] {
        let e = dab(&mut s, mode).unwrap_err().to_string();
        assert!(e.contains("only the Normal mode"), "{mode}: {e}");
    }
}

/// A mask or alpha channel has no colour channels to mix: the four modes refuse there, in Lab and
/// CMYK, and leave the document as it was (they never paint as Normal).
#[test]
fn single_channel_targets_refuse_the_blend_modes() {
    for mode in ["lab", "cmyk"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 48, "height": 32, "depth": 8, "mode": mode, "background": "white"})).unwrap();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        for target in [json!("mask"), json!({"channel": 0})] {
            for blend in ["hue", "saturation", "color", "luminosity"] {
                let p = json!({"points": [[24, 16]], "size": 12, "hardness": 100, "area": 0, "tolerance": 0, "style": "dab", "state": 1, "mode": blend, "target": target});
                let e = s.execute(CMD, p).unwrap_err().to_string();
                assert!(e.contains("single channel or a mask"), "{mode} {target} {blend}: {e}");
            }
        }
        assert!(s.active().unwrap().doc == before, "{mode}: nothing painted");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{mode}: no history state");
    }
}

/// One selected colour component, by the target or by the Channels panel, is a single channel too: the four modes
/// refuse there, and leave the document as it was.
#[test]
fn one_selected_colour_component_refuses_the_blend_modes() {
    for mode in ["lab", "cmyk"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 48, "height": 32, "depth": 8, "mode": mode, "background": "white"})).unwrap();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        for blend in ["hue", "saturation", "color", "luminosity"] {
            let p = json!({"points": [[24, 16]], "size": 12, "hardness": 100, "area": 0, "tolerance": 0, "style": "dab", "state": 1, "mode": blend, "target": {"color": 0}});
            let e = s.execute(CMD, p).unwrap_err().to_string();
            assert!(e.contains("single channel or a mask"), "{mode} target colour 0 {blend}: {e}");
        }
        s.execute("channel.target", json!({"colors": [0]})).unwrap();
        for blend in ["hue", "saturation", "color", "luminosity"] {
            let p = json!({"points": [[24, 16]], "size": 12, "hardness": 100, "area": 0, "tolerance": 0, "style": "dab", "state": 1, "mode": blend});
            let e = s.execute(CMD, p).unwrap_err().to_string();
            assert!(e.contains("single channel or a mask"), "{mode} panel colour 0 {blend}: {e}");
        }
        assert!(s.active().unwrap().doc == before, "{mode}: nothing painted");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{mode}: no history state");
    }
}
