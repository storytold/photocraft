//! #26557: at a Radius about as wide as the image or wider, Shadows/Highlights levels out as in the reference
//! application instead of drifting to the plain mean of the image.

use super::shadows_highlights;
use crate::tone::ShadowsHighlights;

const W: usize = 512;
const H: usize = 256;

/// The measured 512 × 256 document, `scale` times enlarged. Top to bottom in 64-row bands: a gray ramp of 2 px per
/// level, eight flat grays, a step edge 40 | 200 at x 256 and eight flat colours.
fn document(scale: usize) -> Vec<[f32; 4]> {
    const GRAYS: [u8; 8] = [0, 16, 48, 80, 128, 176, 224, 255];
    const COLOURS: [[u8; 3]; 8] = [[60, 20, 20], [20, 60, 20], [40, 40, 90], [120, 60, 30], [200, 60, 60], [60, 200, 60], [220, 200, 120], [230, 180, 200]];
    (0..W * scale * H * scale)
        .map(|i| {
            let (x, y) = (i % (W * scale) / scale, i / (W * scale) / scale);
            let [r, g, b] = match y / 64 {
                0 => [(x / 2) as u8; 3],
                1 => [GRAYS[x / 64]; 3],
                2 => [if x < 256 { 40 } else { 200 }; 3],
                _ => COLOURS[x / 64],
            };
            [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]
        })
        .collect()
}

/// The 8-bit levels on the edge row at x 176, 216, 248 | 256, 264, 336 and at the centres of the grays 16 to 224.
fn levels(scale: usize, p: &ShadowsHighlights) -> [i32; 12] {
    const POINTS: [(usize, usize); 12] =
        [(176, 160), (216, 160), (248, 160), (256, 160), (264, 160), (336, 160), (96, 96), (160, 96), (224, 96), (288, 96), (352, 96), (416, 96)];
    let mut px = document(scale);
    shadows_highlights(&mut px, W * scale, H * scale, p);
    POINTS.map(|(x, y)| (px[y * scale * W * scale + x * scale][0] * 255.0).round() as i32)
}

/// Measured values of the reference application for Shadows or Highlights 100, other values at their defaults.
#[test]
fn every_radius_and_size_matches_the_reference() {
    let shadows = |radius: f32| ShadowsHighlights { shadow_amount: 100.0, shadow_radius: radius, ..Default::default() };
    let highlights = ShadowsHighlights { shadow_amount: 0.0, highlight_amount: 100.0, highlight_radius: 2500.0, ..Default::default() };
    for (what, scale, p, within, want) in [
        ("Shadows, Radius 30", 1, shadows(30.0), 4, [129, 118, 94, 208, 204, 201, 83, 138, 137, 144, 179, 224]),
        ("Shadows, Radius 100", 1, shadows(100.0), 4, [105, 94, 84, 208, 205, 202, 71, 122, 125, 143, 179, 224]),
        ("Shadows, Radius 1000", 1, shadows(1000.0), 4, [106, 106, 104, 207, 202, 202, 67, 115, 126, 147, 181, 225]),
        ("Shadows, Radius 2500", 1, shadows(2500.0), 3, [109, 108, 108, 207, 202, 202, 67, 115, 127, 147, 181, 225]),
        ("Shadows, Radius 1000, 1024 × 512", 2, shadows(1000.0), 4, [105, 102, 100, 207, 203, 202, 65, 114, 125, 145, 181, 225]),
        ("Highlights, Radius 2500", 1, highlights, 4, [39, 39, 39, 171, 138, 137, 16, 46, 75, 109, 128, 157]),
    ] {
        let got = levels(scale, &p);
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= within), "{what}: {got:?} vs the reference's {want:?} (within {within})");
    }
}

/// The first and the last pixel of an axis can be the same one or neighbours. A flat image has the same neighbourhood
/// at every Radius.
#[test]
fn thin_flat_images_do_not_depend_on_the_radius() {
    for (w, h) in [(1, 1), (2, 1), (1, 7), (300, 3)] {
        let run = |radius: f32| {
            let mut px = vec![[0.2, 0.2, 0.2, 1.0]; w * h];
            shadows_highlights(&mut px, w, h, &ShadowsHighlights { shadow_amount: 100.0, shadow_radius: radius, ..Default::default() });
            px
        };
        let (narrow, wide) = (run(0.0), run(2500.0));
        assert!(narrow.iter().zip(&wide).all(|(a, b)| (a[0] - b[0]).abs() < 0.01), "{w} × {h}: {:?} vs {:?}", narrow[0], wide[0]);
    }
}

/// The change from the box passes to the exact Gaussian is gradual: around the widths where it starts and ends, a tiny
/// step of the Radius changes no pixel visibly.
#[test]
fn a_tiny_step_of_the_radius_does_not_jump() {
    let run = |radius: f32| {
        let mut px: Vec<[f32; 4]> = [0.2, 0.8, 0.2, 0.8].map(|v| [v, v, v, 1.0]).to_vec();
        let p = ShadowsHighlights { shadow_amount: 100.0, shadow_tone: 100.0, shadow_radius: radius, black_clip: 0.0, white_clip: 0.0, ..Default::default() };
        shadows_highlights(&mut px, 2, 2, &p);
        px
    };
    // Gaussians of a quarter and of half the 2 px side.
    for (below, above) in [(0.4376, 0.4378), (0.8752, 0.8754)] {
        let (a, b) = (run(below), run(above));
        assert!(a.iter().zip(&b).all(|(a, b)| (a[0] - b[0]).abs() < 0.02), "Radius {below} to {above}: {a:?} vs {b:?}");
    }
}
