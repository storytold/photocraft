//! #26558: Color scales the colour of the corrected regions as much as the reference application
//! does and never saturates less as it rises, while Color 0 and +20 keep their results and grays
//! stay gray.

use super::shadows_highlights;
use crate::tone::ShadowsHighlights;

const W: usize = 512;
const H: usize = 256;
/// The bottom band's colour patches, 64 px wide; the last two are not in the issue's table.
const PATCHES: [[u8; 3]; 8] = [[60, 20, 20], [20, 60, 20], [40, 40, 90], [120, 60, 30], [200, 60, 60], [60, 200, 60], [220, 200, 120], [128, 128, 128]];
const GRAY: usize = 7;

/// The issue's 512 × 256 8-bit document, in 64 px bands: a gray ramp, the flat gray patches
/// 0 16 48 80 128 176 224 255, a step edge 40 | 200 and the colour patches.
fn document() -> Vec<[f32; 4]> {
    (0..W * H)
        .map(|i| {
            let (x, y) = (i % W, i / W);
            let c = match y / 64 {
                0 => [(x * 255 / (W - 1)) as u8; 3],
                1 => [[0, 16, 48, 80, 128, 176, 224, 255][x / 64]; 3],
                2 => [if x < W / 2 { 40 } else { 200 }; 3],
                _ => PATCHES[x / 64],
            };
            [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, 1.0]
        })
        .collect()
}

/// The 8-bit levels of each colour patch's middle after Shadows 100, Radius 30 and `color`, the
/// other settings at their defaults.
fn patches(color: f32) -> [[i32; 3]; 8] {
    let p = ShadowsHighlights { shadow_amount: 100.0, shadow_radius: 30.0, color, ..Default::default() };
    let mut px = document();
    shadows_highlights(&mut px, W, H, &p);
    std::array::from_fn(|i| {
        let q = px[224 * W + i * 64 + 32];
        [0, 1, 2].map(|c| (q[c] * 255.0).round() as i32)
    })
}

/// `want` holds the reference's levels for the first four patches.
fn assert_near(color: f32, tolerance: i32, want: [[i32; 3]; 4]) {
    let got = patches(color);
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        let off = g.iter().zip(w).map(|(a, b)| (a - b).abs()).max().unwrap_or(0);
        assert!(off <= tolerance, "Color {color}, patch {:?}: {g:?} vs the reference's {w:?}", PATCHES[i]);
    }
}

#[test]
fn color_100_and_minus_100_saturate_like_the_reference() {
    assert_near(100.0, 3, [[222, 55, 55], [30, 182, 30], [101, 101, 255], [220, 83, 14]]);
    assert_near(-100.0, 3, [[111, 103, 103], [114, 126, 114], [113, 113, 131], [147, 107, 87]]);
}

#[test]
fn color_75_and_minus_75_saturate_like_the_reference() {
    assert_near(75.0, 4, [[202, 63, 63], [46, 173, 46], [100, 100, 251], [209, 88, 27]]);
    assert_near(-75.0, 4, [[114, 101, 101], [112, 128, 112], [113, 113, 135], [150, 107, 86]]);
}

#[test]
fn a_higher_color_never_saturates_less() {
    let spreads = |color: f32| patches(color).map(|c| c.iter().max().unwrap_or(&0) - c.iter().min().unwrap_or(&0));
    let mut before = spreads(-100.0);
    for color in (-95..=100).step_by(5) {
        let now = spreads(color as f32);
        for (i, (b, n)) in before.iter().zip(now).enumerate() {
            // One level for rounding.
            assert!(n >= b - 1, "Color {color}, patch {:?}: channel spread {n} after {b} at the step before", PATCHES[i]);
        }
        before = now;
    }
}

#[test]
fn color_0_and_20_keep_their_results_and_grays_stay_gray() {
    assert_near(0.0, 3, [[133, 93, 93], [97, 137, 97], [110, 110, 160], [162, 102, 72]]);
    assert_near(20.0, 3, [[158, 82, 82], [78, 150, 78], [106, 106, 194], [179, 96, 55]]);
    for color in [-100.0, -50.0, 0.0, 20.0, 90.0, 100.0] {
        let [r, g, b] = patches(color)[GRAY];
        assert!(r == g && g == b, "Color {color}: gray patch came out {r}/{g}/{b}");
    }
}
