//! #18562: Merge to HDR Pro keeps the bracket's white balance. A camera whose response is not the
//! sRGB curve (a JPEG tone curve with more contrast) used to give the merge a strong cast: the
//! radiance was scaled per channel, each channel's gain set by its own median code value, and in
//! a coloured scene those medians sit at different points of the curve.

use super::*;

const W: usize = 240;
const H: usize = 160;

/// A camera JPEG's tone curve: sRGB with extra contrast (darker shadows, brighter highlights).
fn camera(lin: f32) -> f32 {
    let d = linear_to_srgb(lin.clamp(0.0, 1.0));
    d - 0.1 * (std::f32::consts::TAU * d).sin()
}

/// A landscape in linear light: a neutral grey ramp (x < 40), then a blue sky (y < 60) with white
/// clouds, green-grey hills (y 60..120) and a dark foreground, with a little texture.
fn landscape() -> Vec<[f32; 3]> {
    let s = srgb_to_linear;
    (0..W * H)
        .map(|i| {
            let (x, y) = (i % W, i / W);
            let n = ((x * 7 + y * 13) % 11) as f32 / 110.0;
            if x < 40 {
                let v = s(0.05 + 0.9 * y as f32 / H as f32);
                [v, v, v]
            } else if y < 60 {
                if (x / 40 + y / 20) % 3 == 0 { [s(0.97 - n); 3] } else { [s(0.35 + n), s(0.55 + n), s(0.88)] }
            } else if y < 120 {
                [s(0.30 + n), s(0.36 + n), s(0.33 + n)]
            } else {
                [s(0.10 + n), s(0.12 + n), s(0.08 + n)]
            }
        })
        .collect()
}

/// One frame at Exposure `ev`: the scene times 2^ev, through the camera curve, as 8-bit codes.
fn frame(scene: &[[f32; 3]], ev: f32) -> Vec<[f32; 4]> {
    scene.iter().map(|c| c.map(|v| (camera(v * 2f32.powf(ev)) * 255.0).round() / 255.0)).map(|[r, g, b]| [r, g, b, 1.0]).collect()
}

fn bracket() -> Vec<Vec<[f32; 4]>> {
    let sc = landscape();
    vec![frame(&sc, -2.0), frame(&sc, 0.0), frame(&sc, 2.0)]
}

/// Mean RGB of the grey ramp rows `y0..y1`.
fn grey_mean(px: &[[f32; 4]], y0: usize, y1: usize) -> [f64; 3] {
    let mut m = [0.0f64; 3];
    for y in y0..y1 {
        for x in 0..40 {
            for c in 0..3 {
                m[c] += f64::from(px[y * W + x][c]);
            }
        }
    }
    m.map(|v| v / ((y1 - y0) * 40) as f64)
}

/// The largest channel's ratio to the smallest (1 = neutral).
fn spread(m: [f64; 3]) -> f64 {
    m.iter().copied().fold(f64::MIN, f64::max) / m.iter().copied().fold(f64::MAX, f64::min).max(1e-12)
}

fn merged(base: usize) -> Merged {
    let frames = bracket();
    let refs: Vec<&[[f32; 4]]> = frames.iter().map(Vec::as_slice).collect();
    merge(W, H, &refs, &MergeOptions { exposures: vec![0.25, 1.0, 4.0], remove_ghosts: false, ghost_base: Some(base), response: None })
}

#[test]
fn a_grey_ramp_in_a_coloured_scene_stays_neutral_in_the_radiance() {
    for base in 0..3 {
        let m = merged(base);
        // The ramp's dark, middle and bright thirds.
        for (y0, y1) in [(10, 50), (60, 100), (110, 150)] {
            let g = grey_mean(&m.px, y0, y1);
            assert!(spread(g) < 1.02, "base {base}, rows {y0}..{y1}: grey radiance {g:?}");
        }
    }
}

#[test]
fn every_tone_mapping_method_keeps_grey_neutral() {
    let m = merged(1);
    for method in [
        ToneMethod::LocalAdaptation(HdrToning { radius: 7.0, strength: 0.52, ..Default::default() }),
        ToneMethod::ExposureGamma { exposure: 0.0, gamma: 1.0 },
        ToneMethod::HighlightCompression,
        ToneMethod::EqualizeHistogram,
    ] {
        let mut px = m.px.clone();
        tone_map(&mut px, W, H, &method);
        let g = grey_mean(&px, 60, 100).map(|v| v * 255.0);
        let (lo, hi) = (g.iter().copied().fold(f64::MAX, f64::min), g.iter().copied().fold(f64::MIN, f64::max));
        assert!(hi - lo < 1.5, "{method:?}: grey comes out {g:?}");
    }
}

#[test]
fn the_sky_keeps_its_hue_whichever_exposure_is_the_base() {
    let input = bracket()[1][30 * W + 60];
    let share = |p: [f32; 4]| p[1] / (p[0] + p[1] + p[2]);
    for base in 0..3 {
        let mut px = merged(base).px;
        tone_map(&mut px, W, H, &ToneMethod::HighlightCompression);
        let q = px[30 * W + 60];
        // Blue sky stays blue (R < G < B) with the middle exposure's green share, not purple.
        assert!(q[0] < q[1] && q[1] < q[2], "base {base}: sky {q:?}");
        assert!((share(q) - share(input)).abs() < 0.05, "base {base}: sky {q:?} vs input {input:?}");
    }
}
