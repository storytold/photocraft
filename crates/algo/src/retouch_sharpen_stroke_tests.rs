//! The Protect Detail drag rule of [`local_sharpen_stroke`] (#13040): relations only.

use super::*;

const W: usize = 80;
const H: usize = 5;
const EDGE: usize = 40;

fn step() -> Vec<f32> {
    (0..W * H)
        .flat_map(|i| {
            let g = if i % W < EDGE { 96.0 } else { 160.0 } / 255.0;
            [g, g, g, 1.0]
        })
        .collect()
}

fn row(data: &[f32]) -> Vec<f32> {
    (0..W).map(|x| data[(H / 2 * W + x) * 4] * 255.0).collect()
}

/// `dabs` dabs of a stroke, each adding its step from the pre-stroke pixels.
fn stroke(src: &[f32], dabs: usize) -> Vec<f32> {
    let mut work = src.to_vec();
    for _ in 0..dabs {
        let out = local_sharpen_stroke(src, W, H, 4, Some(3), (0, 0, W, H), 1.0, &PROTECT_DETAIL_STROKE);
        work.iter_mut().zip(src.iter().zip(&out)).for_each(|(w, (s, o))| *w += o - s);
    }
    work
}

#[test]
fn uniform_areas_and_alpha_stay_as_they_were() {
    let flat: Vec<f32> = (0..W * H).flat_map(|_| [0.4, 0.4, 0.4, 0.7]).collect();
    let out = local_sharpen_stroke(&flat, W, H, 4, Some(3), (0, 0, W, H), 1.0, &PROTECT_DETAIL_STROKE);
    assert!(out.iter().zip(&flat).all(|(o, f)| (o - f).abs() < 1e-6));
}

#[test]
fn a_stroke_never_crosses_the_levels_it_found_and_deepens_with_more_dabs() {
    let src = step();
    let mut last = (96.0f32, 160.0f32);
    for dabs in [1, 4, 8, 16] {
        let r = row(&stroke(&src, dabs));
        assert!(r[..EDGE].iter().all(|&v| v <= 96.0 + 1e-3), "{dabs} dabs: dark side rises: {r:?}");
        assert!(r[EDGE..].iter().all(|&v| v >= 160.0 - 1e-3), "{dabs} dabs: light side falls: {r:?}");
        assert!(r[EDGE - 1] < last.0 && r[EDGE] > last.1, "{dabs} dabs do not deepen the edge: {r:?}");
        last = (r[EDGE - 1], r[EDGE]);
    }
}
