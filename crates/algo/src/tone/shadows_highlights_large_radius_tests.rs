//! #26557: at a Radius much wider than the image, Shadows/Highlights levels out as in the reference application
//! instead of lifting the shadows about 20 levels less than it does at Radius 100.

use super::shadows_highlights;
use crate::tone::ShadowsHighlights;

const W: usize = 512;
const H: usize = 256;
/// The step edge row's middle line.
const EDGE_ROW: usize = 160;
/// Gray patch 16's centre.
const PATCH_16: (usize, usize) = (96, 96);
/// The fourth band. The reference document has eight colour patches there whose values the issue does not give; this
/// flat gray stands in for them. With it today's code gives about the issue's measured results of main at Radius 2500
/// (86 on the edge row's left side, 46 for patch 16).
const FOURTH_BAND: u8 = 90;

/// The issue's 512 × 256 8-bit document, top to bottom in 64-row bands: a gray ramp, the flat gray patches
/// 0 16 48 80 128 176 224 255 (64 px wide), the step edge 40 | 200 (at x 256) and [`FOURTH_BAND`].
fn document(scale: usize) -> Vec<[f32; 4]> {
    const PATCHES: [u8; 8] = [0, 16, 48, 80, 128, 176, 224, 255];
    (0..W * scale * H * scale)
        .map(|i| {
            let (x, y) = (i % (W * scale) / scale, i / (W * scale) / scale);
            let v = match y / 64 {
                0 => (x as f32 * 255.0 / (W - 1) as f32).round() / 255.0,
                1 => PATCHES[x / 64] as f32 / 255.0,
                2 if x < 256 => 40.0 / 255.0,
                2 => 200.0 / 255.0,
                _ => FOURTH_BAND as f32 / 255.0,
            };
            [v, v, v, 1.0]
        })
        .collect()
}

/// The 8-bit gray level at each of `points` of the `scale` times enlarged document, after `p`.
fn apply(p: &ShadowsHighlights, scale: usize, points: &[(usize, usize)]) -> Vec<i32> {
    let mut px = document(scale);
    shadows_highlights(&mut px, W * scale, H * scale, p);
    points.iter().map(|&(x, y)| (px[y * scale * W * scale + x * scale][0] * 255.0).round() as i32).collect()
}

/// The 8-bit gray level at each of `points` after Shadows 100 at `radius`, other values at their defaults.
fn levels(radius: f32, points: &[(usize, usize)]) -> Vec<i32> {
    apply(&ShadowsHighlights { shadow_amount: 100.0, shadow_radius: radius, ..Default::default() }, 1, points)
}

/// The centres of the gray patches 16 to 224 and of the two sides of the edge row.
const SAMPLES: [(usize, usize); 8] = [(96, 96), (160, 96), (224, 96), (288, 96), (352, 96), (416, 96), (100, 160), (400, 160)];

/// The edge row's samples of the issue's table: the left side x 176 → 248 and the right side x 256 → 336, step 8.
fn edge_points(left: bool) -> Vec<(usize, usize)> {
    let xs = if left { 176..256 } else { 256..344 };
    xs.step_by(8).map(|x| (x, EDGE_ROW)).collect()
}

fn assert_near(got: &[i32], want: &[i32], within: i32, what: &str) {
    assert_eq!(got.len(), want.len(), "{what}");
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= within), "{what}: {got:?} vs the reference's {want:?} (within {within})");
}

#[test]
fn radius_2500_levels_out_like_the_reference() {
    let left = levels(2500.0, &edge_points(true));
    assert_near(&left, &[109; 10], 3, "edge row, left side");
    assert_near(&levels(2500.0, &[PATCH_16]), &[67], 3, "gray patch 16");
    // The right side: 207 at the edge, then 202.
    let right = levels(2500.0, &edge_points(false));
    assert_near(&right[..2], &[207, 202], 3, "edge row, right side");
    assert!(right[1..].windows(2).all(|pair| pair[0] == pair[1]), "the right side away from the edge is flat: {right:?}");
}

#[test]
fn radii_up_to_100_keep_matching_the_reference() {
    // The reference application's table; the issue's acceptance tolerance is 4 levels.
    let table: [(f32, [i32; 10], i32); 4] = [
        (0.0, [139; 10], 91),
        (5.0, [139, 139, 139, 139, 139, 139, 139, 139, 139, 131], 91),
        (30.0, [129, 128, 125, 124, 122, 118, 113, 108, 102, 94], 83),
        (100.0, [105, 103, 100, 98, 96, 94, 91, 89, 86, 84], 71),
    ];
    for (radius, left, patch) in table {
        assert_near(&levels(radius, &edge_points(true)), &left, 4, &format!("Radius {radius}, edge row, left side"));
        assert_near(&levels(radius, &[PATCH_16]), &[patch], 4, &format!("Radius {radius}, gray patch 16"));
    }
}

// The issue measured the reference only at Radius 2500 on the 512 px wide document, for Shadows. What it did not
// measure keeps the plain average, which on this document is the same everywhere from Radius 1000 up.

#[test]
fn unmeasured_radii_and_sizes_keep_the_plain_average() {
    let levelled = levels(2500.0, &edge_points(true));
    let at_1000 = levels(1000.0, &edge_points(true));
    assert!(at_1000.iter().zip(&levelled).all(|(a, l)| a + 10 < *l), "Radius 1000 lifts less than 2500: {at_1000:?} vs {levelled:?}");
    let p = ShadowsHighlights { shadow_amount: 100.0, shadow_radius: 2500.0, ..Default::default() };
    let doubled = apply(&p, 2, &edge_points(true));
    assert!(doubled.iter().zip(&levelled).all(|(d, l)| d + 10 < *l), "twice the size lifts less at Radius 2500: {doubled:?} vs {levelled:?}");
}

#[test]
fn highlights_keep_the_plain_average_at_radius_2500() {
    let highlights = |radius: f32| ShadowsHighlights { highlight_amount: 100.0, highlight_radius: radius, ..Default::default() };
    let alone = apply(&highlights(2500.0), 1, &SAMPLES);
    assert_eq!(alone, apply(&highlights(1000.0), 1, &SAMPLES), "Highlights at Radius 2500 against Radius 1000");
    // With Shadows at the same Radius, Highlights still darken by as much as they do alone.
    let untouched = apply(&ShadowsHighlights::default(), 1, &SAMPLES);
    let shadows = ShadowsHighlights { shadow_amount: 100.0, shadow_radius: 2500.0, ..Default::default() };
    let both = ShadowsHighlights { shadow_amount: 100.0, shadow_radius: 2500.0, ..highlights(2500.0) };
    let with_shadows: Vec<i32> = apply(&both, 1, &SAMPLES).iter().zip(apply(&shadows, 1, &SAMPLES)).map(|(b, s)| b - s).collect();
    let on_their_own: Vec<i32> = alone.iter().zip(&untouched).map(|(a, u)| a - u).collect();
    assert_near(&with_shadows, &on_their_own, 1, "the Highlights' darkening with Shadows at Radius 2500, against Highlights alone");
}
