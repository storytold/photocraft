//! #26955: how Localized Color Clusters fades, against the reference application's mask. The
//! fixture is the issue's: a 256 × 40 px 8-bit document, one click on a red swatch at (4, 35),
//! Fuzziness 40, and a row of fully saturated hues read at y 15.

use super::*;
use photocraft_color::convert::srgb_to_lab;

const W: usize = 256;
const CLICK: [(f32, f32); 1] = [(4.0, 35.0)];

/// The hue rows (y 10 to 19, column x is the hue x · 360 / 256°) above a red swatch (y 30 to 39).
fn document() -> Vec<[f32; 4]> {
    let hue = |x: usize| {
        let sextant = x as f32 * 6.0 / 256.0;
        [5.0, 3.0, 1.0].map(|n: f32| {
            let k = (n + sextant).rem_euclid(6.0);
            ((1.0 - k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() / 255.0
        })
    };
    let lab = |rgb: [f32; 3]| {
        let [l, a, b] = quantize_lab8(srgb_to_lab(rgb));
        [l, a, b, 1.0]
    };
    let mut px = vec![lab([1.0; 3]); W * 40];
    for (i, p) in px.iter_mut().enumerate() {
        match (i % W, i / W) {
            (x, 10..20) => *p = lab(hue(x)),
            (0..8, 30..) => *p = lab([1.0, 0.0, 0.0]),
            _ => {}
        }
    }
    px
}

/// The mask of one click on the red swatch, with Range as a percentage of the 256 px side.
fn mask(range: Option<f32>) -> Vec<f32> {
    let px = document();
    let [l, a, b, _] = px[35 * W + 4];
    color_range_lab(&px, W, &LabRange::point([l, a, b]), 40.0, true, range.map(|r| (r / 100.0 * W as f32, CLICK.as_slice())))
}

/// The hue row at x 0, 8 and 16, 0..255.
fn hue_row(mask: &[f32]) -> [i32; 3] {
    [0, 8, 16].map(|x| (mask[15 * W + x] * 255.0).round() as i32)
}

#[test]
fn a_cluster_fades_as_softly_as_the_reference() {
    let got = hue_row(&mask(Some(50.0)));
    assert!(got.iter().zip([237, 173, 1]).all(|(got, want)| (got - want).abs() <= 10), "{got:?} for [237, 173, 1]");
}

#[test]
fn a_smaller_range_never_selects_more() {
    let masks = [100.0, 75.0, 50.0, 25.0, 10.0, 0.0].map(|r| mask(Some(r)));
    for (wide, narrow) in masks.iter().zip(&masks[1..]) {
        assert!(wide.iter().zip(narrow).all(|(w, n)| n <= w));
        assert!(narrow.iter().sum::<f32>() < wide.iter().sum::<f32>());
    }
}

#[test]
fn a_cluster_ends_at_its_radius() {
    // Range 10 % is 25.6 px; the red end of the hue row is 20.4 px from the click.
    let m = mask(Some(10.0));
    let far = |i: usize| ((i % W) as f32 - CLICK[0].0).hypot((i / W) as f32 - CLICK[0].1) >= 25.6;
    assert!(m.iter().enumerate().filter(|(i, _)| far(*i)).all(|(_, v)| *v == 0.0));
    assert!(hue_row(&m)[0] > 0);
}

#[test]
fn without_clusters_only_the_colour_decides() {
    let px = document();
    let [l, a, b, _] = px[35 * W + 4];
    let range = LabRange::point([l, a, b]);
    let plain: Vec<f32> = px.iter().map(|p| lab_range_coverage_8bit([p[0], p[1], p[2]], &range, 40.0)).collect();
    assert_eq!(mask(None), plain);
}
