//! #26558: Color +100 and -100 scale the colour of the corrected regions as much as the reference
//! application does, without clipping the channels, while Color 0 and +20 keep their results and
//! grays stay gray.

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

fn assert_near(color: f32, got: [[i32; 3]; 8], want: [[i32; 3]; 4]) {
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        let off = g.iter().zip(w).map(|(a, b)| (a - b).abs()).max().unwrap_or(0);
        assert!(off <= 3, "Color {color}, patch {:?}: {g:?} vs the reference's {w:?}", PATCHES[i]);
    }
}

#[test]
fn color_100_and_minus_100_saturate_like_the_reference() {
    assert_near(100.0, patches(100.0), [[222, 55, 55], [30, 182, 30], [101, 101, 255], [220, 83, 14]]);
    assert_near(-100.0, patches(-100.0), [[111, 103, 103], [114, 126, 114], [113, 113, 131], [147, 107, 87]]);
}

#[test]
fn color_0_and_20_keep_their_results_and_grays_stay_gray() {
    assert_near(0.0, patches(0.0), [[133, 93, 93], [97, 137, 97], [110, 110, 160], [162, 102, 72]]);
    assert_near(20.0, patches(20.0), [[158, 82, 82], [78, 150, 78], [106, 106, 194], [179, 96, 55]]);
    for color in [-100.0, -50.0, 0.0, 20.0, 90.0, 100.0] {
        let [r, g, b] = patches(color)[GRAY];
        assert!(r == g && g == b, "Color {color}: gray patch came out {r}/{g}/{b}");
    }
}
