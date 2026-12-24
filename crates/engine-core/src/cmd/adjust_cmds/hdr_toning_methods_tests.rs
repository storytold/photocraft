//! #14725: HDR Toning's Method: Exposure and Gamma, Highlight Compression and Equalize Histogram
//! next to Local Adaptation (the default), checked against the reference application's samples on
//! the epic's 8-bit sRGB test document (within 3 levels).

use super::*;

const CMD: &str = "image.adjustments.hdrToning";
const PATCHES: [u32; 8] = [0, 16, 48, 80, 128, 176, 224, 255];
const COLOURS: [[u32; 3]; 8] = [[60, 20, 20], [20, 60, 20], [40, 40, 90], [120, 60, 30], [200, 60, 60], [60, 200, 60], [220, 200, 120], [230, 180, 200]];

/// The epic's 512 x 256 document: a ramp (rows 0-63, column x is level x/2), eight flat grey
/// patches (rows 64-127), a 40 | 200 step edge at x 256 (rows 128-191) and eight colour patches
/// (rows 192-255).
fn document(depth: u64) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 512, "height": 256, "depth": depth})).unwrap();
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let grey = |v: u32| [v as f32 / 255.0; 3];
        let data: Vec<f32> = (b.y0..b.y1)
            .flat_map(|y| (b.x0..b.x1).map(move |x| (x as usize, y)))
            .flat_map(|(x, y)| {
                let c = match y {
                    0..64 => grey(x as u32 / 2),
                    64..128 => grey(PATCHES[x / 64]),
                    128..192 => grey(if x < 256 { 40 } else { 200 }),
                    _ => COLOURS[x / 64].map(|v| v as f32 / 255.0),
                };
                photocraft_raster::from_rgba(&fmt, [c[0], c[1], c[2], 1.0])
            })
            .collect();
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    s
}

fn level(s: &Session, x: i32, y: i32) -> [f32; 3] {
    let d = s.active().unwrap();
    let q = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y);
    [q[0] * 255.0, q[1] * 255.0, q[2] * 255.0]
}

/// The toned grey patch of level `v` (its centre).
fn patch(s: &Session, v: u32) -> f32 {
    let i = PATCHES.iter().position(|p| *p == v).unwrap() as i32;
    level(s, i * 64 + 32, 96)[0]
}

fn toned(p: Value) -> Session {
    let mut s = document(8);
    s.execute(CMD, p).unwrap();
    s
}

fn assert_near(got: f32, want: f32, what: &str) {
    assert!((got - want).abs() <= 3.0, "{what}: got {got:.1}, the reference gives {want}");
}

#[test]
fn exposure_and_gamma_matches_the_reference_samples() {
    let s = toned(json!({"method": "exposureGamma", "exposure": 1, "gamma": 2}));
    for (from, to) in [(128, 120.0), (176, 225.0), (80, 44.0)] {
        assert_near(patch(&s, from), to, &format!("grey {from}"));
    }
    // Exposure 0, Gamma 1 changes nothing.
    let s = toned(json!({"method": "exposureGamma", "exposure": 0, "gamma": 1}));
    for v in PATCHES {
        assert_near(patch(&s, v), v as f32, &format!("grey {v} unchanged"));
    }
}

#[test]
fn highlight_compression_matches_the_reference_samples() {
    let s = toned(json!({"method": "highlightCompression"}));
    for (from, to) in [(255, 188.0), (224, 175.0), (128, 117.0), (16, 16.0)] {
        assert_near(patch(&s, from), to, &format!("grey {from}"));
    }
    let c = level(&s, 4 * 64 + 32, 224);
    for (got, want) in c.into_iter().zip([188.0, 56.0, 56.0]) {
        assert_near(got, want, "colour 200/60/60");
    }
}

#[test]
fn equalize_histogram_matches_the_reference_samples() {
    let s = toned(json!({"method": "equalizeHistogram"}));
    for (from, to) in [(0, 0.0), (16, 7.0), (48, 52.0), (80, 95.0), (128, 158.0), (176, 202.0), (224, 236.0), (255, 255.0)] {
        assert_near(patch(&s, from), to, &format!("grey {from}"));
    }
}

#[test]
fn local_adaptation_is_the_default_method() {
    let (a, b) = (toned(json!({})), toned(json!({"method": "localAdaptation"})));
    for v in PATCHES {
        assert_eq!(patch(&a, v), patch(&b, v), "grey {v}");
    }
    let params = crate::commands::find(CMD).unwrap().params;
    assert!(params.contains(r#""method":"exposureGamma|highlightCompression|equalizeHistogram|localAdaptation"="localAdaptation""#), "{params}");
}

#[test]
fn the_methods_differ_from_local_adaptation() {
    let local = toned(json!({}));
    for method in ["highlightCompression", "equalizeHistogram"] {
        let s = toned(json!({"method": method}));
        assert!(PATCHES.iter().any(|v| (patch(&s, *v) - patch(&local, *v)).abs() > 3.0), "{method} tones like Local Adaptation");
    }
}

#[test]
fn an_unknown_or_malformed_method_is_an_error_and_changes_nothing() {
    for method in [json!("filmic"), json!(""), json!(3), json!(true), json!(["exposureGamma"]), json!({"method": "x"}), json!("ExposureGamma")] {
        let mut s = document(8);
        let before = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        assert!(s.execute(CMD, json!({"method": method})).is_err(), "{method}");
        assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc), "{method} left the document");
        assert_eq!(s.active().unwrap().history.past_len(), history, "{method}");
    }
}

#[test]
fn every_method_keeps_16_and_32_bit_depth_and_survives_extreme_values() {
    for depth in [16, 32] {
        for p in [
            json!({"method": "exposureGamma", "exposure": 5, "gamma": 9.99}),
            json!({"method": "exposureGamma", "exposure": -5, "gamma": 0.01}),
            json!({"method": "highlightCompression"}),
            json!({"method": "equalizeHistogram"}),
        ] {
            let mut s = document(depth);
            let fmt = s.active().unwrap().doc.pixel_format();
            s.execute(CMD, p.clone()).unwrap();
            assert_eq!(s.active().unwrap().doc.pixel_format(), fmt, "{depth}-bit {p}");
            let q = level(&s, 300, 96);
            assert!(q.iter().all(|v| v.is_finite() && (0.0..=255.0).contains(v)), "{depth}-bit {p}: {q:?}");
        }
    }
}

#[test]
fn exposure_and_gamma_refuses_values_past_its_range() {
    for p in [json!({"method": "exposureGamma", "exposure": 1e30}), json!({"method": "exposureGamma", "gamma": -1})] {
        let mut s = document(8);
        assert!(s.execute(CMD, p.clone()).is_err(), "{p}");
    }
}

#[test]
fn equalize_histogram_leaves_a_flat_image_alone() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "backgroundColor", "backgroundColor": [0.35, 0.35, 0.35]})).unwrap();
    let before = level(&s, 3, 3);
    s.execute(CMD, json!({"method": "equalizeHistogram"})).unwrap();
    assert_eq!(level(&s, 3, 3), before);
}
