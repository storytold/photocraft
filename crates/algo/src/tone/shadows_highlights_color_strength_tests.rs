//! #26558: Color never saturates the corrected regions less as it rises, and grays stay gray.

use super::shadows_highlights;
use crate::tone::ShadowsHighlights;

const W: usize = 512;
const H: usize = 256;
/// The bottom band's colour patches, 64 px wide.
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
fn grays_stay_gray() {
    for color in [-100.0, -50.0, 0.0, 20.0, 90.0, 100.0] {
        let [r, g, b] = patches(color)[GRAY];
        assert!(r == g && g == b, "Color {color}: gray patch came out {r}/{g}/{b}");
    }
}
