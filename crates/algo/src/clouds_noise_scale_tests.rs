//! #30229: Filter › Render › Clouds have the same feature size in pixels on every document size,
//! and larger documents only add larger shapes, so the contrast grows with the size up to about
//! 512 px and then stays near the reference application's.
//!
//! The reference numbers are measured in the reference application (RGB 8-bit, square documents,
//! black foreground, white background, levels 0..255, averaged over runs). They are a fit, not a
//! formula, so the checks leave room around them.

use crate::image::Image;
use crate::{Ctx, FilterParams, kernel};
use photocraft_color::ColorMode;
use photocraft_geom::Rect;

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const WHITE: [f32; 4] = [1.0; 4];
const SEEDS: [u32; 4] = [1, 9, 4242, 18916];

/// Clouds (or Difference Clouds over a flat `under`) of seed `seed` on `w` × `h` bounds, rendered
/// only for `out`: the red channel in levels 0..255, row by row.
fn render(w: i32, h: i32, out: Rect, seed: u32, under: Option<[f32; 4]>) -> Vec<f32> {
    let bounds = Rect::new(0, 0, w, h);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
    let params = FilterParams::Clouds { seed, difference: under.is_some(), foreground: BLACK, background: WHITE };
    let mut src = Image::new(out, 4);
    if let Some(px) = under {
        for p in src.data.as_chunks_mut::<4>().0 {
            p.copy_from_slice(&px);
        }
    }
    let px = kernel(&params, &src, out, &ctx);
    assert_eq!(px.len(), out.width() as usize * out.height() as usize * 4, "one output pixel per pixel of `out`");
    px.as_chunks::<4>().0.iter().map(|p| p[0] * 255.0).collect()
}

/// Up to 128 evenly spaced full rows of a square `size` px render, in levels.
fn rows(size: i32, seed: u32) -> Vec<Vec<f32>> {
    let step = (size / 128).max(1);
    (0..size).step_by(step as usize).map(|y| render(size, size, Rect::new(0, y, size, y + 1), seed, None)).collect()
}

/// The statistics the issue measures, over [`rows`] and averaged over [`SEEDS`]: the mean
/// difference to the pixel `d` px to the right for each of `ds`, the mean standard deviation and
/// the mean level.
fn stats(size: i32, ds: &[usize]) -> (Vec<f32>, f32, f32) {
    let (mut diffs, mut sd, mut mean) = (vec![0.0f32; ds.len()], 0.0, 0.0);
    for seed in SEEDS {
        let rows = rows(size, seed);
        for (k, &d) in ds.iter().enumerate() {
            let (sum, n) = rows.iter().flat_map(|r| r.iter().zip(r.iter().skip(d))).fold((0.0, 0.0), |(s, n), (a, b)| (s + (a - b).abs(), n + 1.0));
            diffs[k] += sum / f32::max(n, 1.0) / SEEDS.len() as f32;
        }
        let all: Vec<f32> = rows.into_iter().flatten().collect();
        let n = all.len() as f32;
        let m = all.iter().sum::<f32>() / n;
        let var = all.iter().map(|v| (v - m) * (v - m)).sum::<f32>() / n;
        sd += var.sqrt() / SEEDS.len() as f32;
        mean += m / SEEDS.len() as f32;
    }
    (diffs, sd, mean)
}

/// The reference's mean neighbour differences for d = 1, 4 and 16 px, at 256, 512, 1024 and
/// 2048 px.
const REFERENCE: [(i32, [f32; 3]); 4] = [(256, [0.8, 2.9, 8.6]), (512, [0.8, 3.0, 9.4]), (1024, [0.9, 3.1, 9.9]), (2048, [0.9, 3.2, 10.4])];

/// The features are the same size in pixels on every document: the mean difference between a
/// pixel and the one 1, 4 and 16 px to its right is about the same at 256, 512, 1024 and 2048 px
/// and close to the reference's. Before, the noise was scaled to the document, so these halved
/// with every doubling of the size (2.9 / 1.5 / 0.7 / 0.4 at d = 1).
#[test]
fn neighbour_differences_are_the_same_on_every_size_and_near_the_reference() {
    let ds = [1, 4, 16];
    let measured: Vec<[f32; 3]> = REFERENCE.iter().map(|&(size, _)| stats(size, &ds).0.try_into().unwrap_or([0.0; 3])).collect();
    for (&(size, want), got) in REFERENCE.iter().zip(&measured) {
        eprintln!("{size} px: d = 1, 4, 16: {got:?}, reference {want:?}");
    }
    for (&(size, want), got) in REFERENCE.iter().zip(&measured) {
        for k in 0..3 {
            // A quarter of the reference's value, and half a level for the finest differences.
            let room = want[k] * 0.25 + 0.5;
            assert!((got[k] - want[k]).abs() < room, "{size} px, d = {}: {} where the reference has {}", ds[k], got[k], want[k]);
        }
    }
    for k in 0..3 {
        let (lo, hi) = measured.iter().fold((f32::MAX, 0.0f32), |(lo, hi), m| (lo.min(m[k]), hi.max(m[k])));
        assert!(hi / lo < 1.25, "d = {}: {lo}..{hi} across the sizes", ds[k]);
    }
}

/// Larger documents only add larger shapes: the mean standard deviation grows from 64 px to
/// 512 px, and from 512 px up it stays near the reference's 37 to 39 levels. The mean level stays
/// near the middle. Before, it was about 52 at every size.
#[test]
fn the_spread_grows_up_to_512_px_and_then_stays_near_the_reference() {
    let sd: Vec<(i32, f32, f32)> = [64, 256, 512, 1024, 2048]
        .into_iter()
        .map(|size| {
            let (_, sd, mean) = stats(size, &[]);
            (size, sd, mean)
        })
        .collect();
    eprintln!("(size, standard deviation, mean level): {sd:?}");
    assert!(sd[0].1 < sd[1].1 && sd[1].1 < sd[2].1, "grows from 64 to 512 px: {sd:?}");
    for &(size, s, _) in &sd[2..] {
        assert!((31.0..45.0).contains(&s), "{size} px: standard deviation {s}, the reference has 37 to 39: {sd:?}");
    }
    for &(size, _, mean) in &sd {
        assert!((112.0..143.0).contains(&mean), "{size} px: mean level {mean}");
    }
}

/// The mean jump from the last column into the first and between two columns in the middle,
/// and the same down the rows, of a square `size` px render.
fn seams(size: i32) -> [(f32, f32); 2] {
    let col = |x: i32| render(size, size, Rect::new(x, 0, x + 1, size), 7, None);
    let row = |y: i32| render(size, size, Rect::new(0, y, size, y + 1), 7, None);
    let jump = |a: Vec<f32>, b: Vec<f32>| a.iter().zip(&b).map(|(a, b)| (a - b).abs()).sum::<f32>() / a.len() as f32;
    let m = size / 2;
    [(jump(col(size - 1), col(0)), jump(col(m), col(m + 1))), (jump(row(size - 1), row(0)), jump(row(m), row(m + 1)))]
}

/// Square power-of-two sizes from 128 px up still tile without a seam, both ways.
#[test]
fn square_powers_of_two_still_tile() {
    for size in [128, 256, 512, 1024, 2048] {
        for (axis, (seam, inside)) in ["left to right", "top to bottom"].into_iter().zip(seams(size)) {
            assert!(inside > 0.0 && seam < inside * 3.0 + 2.5, "{size} px {axis}: seam {seam} vs {inside} inside");
        }
    }
}

/// No flat areas of pure foreground or background (#9959): at every size no pixel reaches either
/// colour, and the clouds stay clear of them by the curve's margin.
#[test]
fn no_pixel_reaches_the_foreground_or_background() {
    for size in [32, 128, 512, 2048] {
        for seed in SEEDS {
            for row in rows(size, seed) {
                for v in row {
                    assert!((5.0..250.0).contains(&v), "{size} px seed {seed}: level {v}");
                }
            }
        }
    }
}

/// Difference Clouds use the same pattern as Clouds for the same seed: over white they are the
/// clouds inverted, at a size where the noise now has fewer cells than before.
#[test]
fn difference_clouds_share_the_pattern() {
    for size in [64, 1024] {
        let out = Rect::new(0, size / 3, size, size / 3 + 4);
        let clouds = render(size, size, out, 9, None);
        let diff = render(size, size, out, 9, Some(WHITE));
        for (c, d) in clouds.iter().zip(&diff) {
            assert!((c + d - 255.0).abs() < 0.01, "{size} px: {c} + {d} ≠ 255");
        }
    }
}

/// An explicit seed gives the same pixels on every run, rendered whole or in parts (as tiles and
/// a smart filter's re-render ask for them); another seed other pixels.
#[test]
fn a_seed_gives_the_same_pixels_whole_or_in_parts() {
    let all = render(600, 400, Rect::new(0, 0, 600, 400), 9, None);
    assert_eq!(all, render(600, 400, Rect::new(0, 0, 600, 400), 9, None));
    assert_ne!(all, render(600, 400, Rect::new(0, 0, 600, 400), 10, None));
    let part = render(600, 400, Rect::new(250, 100, 380, 170), 9, None);
    for (i, v) in part.iter().enumerate() {
        let (x, y) = (250 + i % 130, 100 + i / 130);
        assert_eq!(*v, all[y * 600 + x], "({x}, {y})");
    }
}

/// Not measured, so as before: on a document that isn't square the longer side decides the
/// coarsest shapes, whichever side it is, so a 2048 × 256 strip has the spread of a 2048 px
/// square along it.
#[test]
fn the_longer_side_decides_the_coarsest_shapes() {
    assert_eq!(crate::render::cloud_scale(2048, 256), crate::render::cloud_scale(256, 2048));
    assert_eq!(crate::render::cloud_scale(2048, 256), crate::render::cloud_scale(2048, 2048));
    assert!(crate::render::cloud_scale(256, 256) < crate::render::cloud_scale(2048, 256));
}

/// Not measured, so as before: a selection only masks the clouds of the whole canvas. The noise
/// is anchored at the bounds, so pixels rendered for a small area inside them equal the same
/// pixels of the whole render.
#[test]
fn an_area_inside_the_bounds_gets_the_whole_canvas_clouds() {
    let size = 512;
    let whole = render(size, size, Rect::new(0, 200, size, 201), 18916, None);
    let part = render(size, size, Rect::new(300, 200, 340, 201), 18916, None);
    assert_eq!(part, whole[300..340]);
}
