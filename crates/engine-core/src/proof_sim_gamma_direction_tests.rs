//! #27360: View › 32-bit Preview Options raises the exposed linear value to Gamma itself, so a larger Gamma darkens,
//! and black stays black at every Gamma. Measured on grey stripes, as displayed = encode(min(1, (2^Exposure × v)^Gamma)).

use super::HdrPreview;
use crate::color_cmds::ColorExt;
use photocraft_color::convert::{linear_to_srgb, srgb_to_linear};
use serde_json::json;

const STRIPES: [u8; 8] = [0, 36, 73, 109, 146, 182, 219, 255];

fn preview(exposure: f32, gamma: f32) -> HdrPreview {
    HdrPreview { highlight_compression: false, exposure, gamma }
}

/// The 8-bit level shown for an encoded stripe, `light` times as bright in linear light.
fn shown(h: &HdrPreview, level: u8, light: f32) -> f32 {
    let v = linear_to_srgb(srgb_to_linear(f32::from(level) / 255.0) * light);
    h.apply(v) * 255.0
}

fn assert_levels(h: &HdrPreview, light: f32, want: [u8; 8]) {
    for (level, want) in STRIPES.into_iter().zip(want) {
        let got = shown(h, level, light);
        assert!((got - f32::from(want)).abs() <= 3.0, "{h:?} at {light}x light: stripe {level} shows {got}, measured {want}");
    }
}

#[test]
fn the_stripes_match_the_measured_levels() {
    assert_levels(&preview(1.0, 2.0), 1.0, [0, 4, 36, 86, 156, 240, 255, 255]);
    assert_levels(&preview(2.0, 0.5), 1.0, [0, 141, 190, 229, 255, 255, 255, 255]);
    assert_levels(&preview(1.5, 0.8), 1.0, [0, 85, 140, 189, 237, 255, 255, 255]);
    assert_levels(&preview(2.0, 1.5), 1.0, [0, 37, 104, 184, 255, 255, 255, 255]);
}

#[test]
fn the_stripes_at_eight_times_the_light_match_the_measured_levels() {
    assert_levels(&preview(1.0, 2.0), 8.0, [0, 80, 255, 255, 255, 255, 255, 255]);
    assert_levels(&preview(2.0, 0.5), 8.0, [0, 225, 255, 255, 255, 255, 255, 255]);
    assert_levels(&preview(1.5, 0.8), 8.0, [0, 184, 255, 255, 255, 255, 255, 255]);
    assert_levels(&preview(2.0, 1.5), 8.0, [0, 174, 255, 255, 255, 255, 255, 255]);
}

#[test]
fn a_larger_gamma_darkens() {
    let mid = |gamma| shown(&preview(0.0, gamma), 128, 1.0);
    assert!(mid(2.0) < mid(1.0) && mid(1.0) < mid(0.5), "{} {} {}", mid(0.5), mid(1.0), mid(2.0));
}

#[test]
fn black_stays_black_at_every_gamma() {
    for gamma in [0.01, 0.1, 1.0, 9.99] {
        for exposure in [-20.0, 0.0, 20.0] {
            let h = preview(exposure, gamma);
            assert_eq!(h.apply(0.0), 0.0, "{h:?}");
            if !h.is_identity() {
                assert_eq!(h.apply(-0.5), 0.0, "{h:?}: negative values count as 0");
            }
        }
    }
    // Everything but black comes out at about 236 to 242.
    let h = preview(-20.0, 0.01);
    for level in STRIPES.into_iter().skip(1) {
        let got = shown(&h, level, 1.0);
        assert!((233.0..=245.0).contains(&got), "stripe {level}: {got}");
    }
}

#[test]
fn gamma_one_is_the_exposure_alone() {
    for exposure in [-2.0, 0.0, 1.0, 3.0] {
        let h = preview(exposure, 1.0);
        for level in STRIPES {
            let want = linear_to_srgb((srgb_to_linear(f32::from(level) / 255.0) * 2f32.powf(exposure)).min(1.0)) * 255.0;
            assert!((shown(&h, level, 1.0) - want).abs() < 1e-3, "{h:?} stripe {level}");
        }
    }
}

#[test]
fn the_display_table_follows_the_command() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": "rgb", "depth": 32})).unwrap();
    s.execute("view.thirtyTwoBitPreviewOptions", json!({"exposure": 1, "gamma": 2})).unwrap();
    let d = s.active().unwrap().doc.clone();
    let lut = s.color().display_lut(&d, 5).unwrap();
    // The node at encoded 0.25: one stop up, then squared, so darker than without the gamma.
    let n = lut.size();
    let got = lut.data()[1 + n + n * n][0];
    let want = linear_to_srgb((srgb_to_linear(0.25) * 2.0).powf(2.0));
    assert!((got - want).abs() < 0.01, "{got} vs {want}");
    assert_eq!(lut.data()[0][0], 0.0, "black stays black");
}
