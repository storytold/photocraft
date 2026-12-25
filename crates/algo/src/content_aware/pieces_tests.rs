//! [`fill_pieces`]: the fill of the fill commands.

use super::*;
use crate::inpaint::Rng;

const W: usize = 220;
const H: usize = 200;

fn square_hole() -> Vec<bool> {
    (0..W * H).map(|i| (70..150).contains(&(i % W)) && (60..140).contains(&(i / W))).collect()
}

fn run(ch: usize, img: &[f32], hole: &[bool], source: &[bool], opts: &FillOptions) -> Vec<f32> {
    fill_pieces(W, H, ch, img.to_vec(), hole, source, opts, &Interrupt::NONE).unwrap()
}

fn outside(hole: &[bool]) -> Vec<bool> {
    hole.iter().map(|h| !h).collect()
}

/// The mean over the marked pixels of the squared difference between a pixel and its right neighbour.
fn grain(img: &[f32], on: impl Fn(usize) -> bool) -> f32 {
    let marked: Vec<f32> = (0..W * H).filter(|i| i % W + 1 < W && on(*i) && on(i + 1)).map(|i| (img[i] - img[i + 1]).powi(2)).collect();
    marked.iter().sum::<f32>() / marked.len() as f32
}

/// A lawn (#1366): grain in every pixel, under a gentle fall of light.
#[test]
fn the_grain_of_a_lawn_goes_on_through_the_hole() {
    let mut rng = Rng::new(5);
    let img: Vec<f32> = (0..W * H).map(|i| 0.4 + 0.1 * (i / W) as f32 / H as f32 + 0.002 * rng.range(-60, 60) as f32).collect();
    let hole = square_hole();
    let out = run(1, &img, &hole, &outside(&hole), &FillOptions::default());
    let (inside, around) = (grain(&out, |i| hole[i]), grain(&img, |i| !hole[i]));
    assert!(inside > 0.7 * around, "grain {inside} in the hole, {around} around it");
    assert!(out.iter().zip(&img).zip(&hole).all(|((a, b), h)| *h || a == b), "only the hole changes");
}

/// A wood behind a lake: both its edge and its texture continue, and neither side invades the other.
#[test]
fn a_shore_goes_on_through_the_hole() {
    let mut rng = Rng::new(9);
    let img: Vec<f32> = (0..W * H).map(|i| if i / W < 100 { 0.3 + 0.004 * rng.range(-50, 50) as f32 } else { 0.8 }).collect();
    let hole = square_hole();
    let out = run(1, &img, &hole, &outside(&hole), &FillOptions::default());
    let wrong = (0..W * H).filter(|i| hole[*i] && (out[*i] > 0.65) != (i / W >= 100)).count();
    assert!(wrong * 50 < 80 * 80, "{wrong} pixels on the wrong side of the shore");
}

#[test]
fn without_colour_adaptation_every_pixel_is_a_copy_of_the_sampling_area() {
    let img: Vec<f32> = (0..W * H).map(|i| i as f32 / (W * H) as f32).collect();
    let hole = square_hole();
    let left: Vec<bool> = (0..W * H).map(|i| !hole[i] && i % W < 70).collect();
    let out = run(1, &img, &hole, &left, &FillOptions { color_adaptation: Adapt::NONE, ..Default::default() });
    for i in (0..W * H).filter(|i| hole[*i]) {
        let from = (out[i] * (W * H) as f32).round() as usize;
        assert!(img[from] == out[i] && left[from], "pixel {i} is no copy from the sampling area");
    }
}

/// The steps left between copies are evened out, within the level's limit.
#[test]
fn colour_adaptation_evens_out_a_fall_of_light() {
    // A pool of light around the hole, so that no displacement leads to the same light.
    let away = |v: usize, size: usize| (v as f32 / size as f32 - 0.5).powi(2);
    let img: Vec<f32> = (0..W * H).map(|i| 0.7 - 0.8 * (away(i % W, W) + away(i / W, H))).collect();
    let hole = square_hole();
    // The biggest step between neighbours, inside the hole or at its edge.
    let steps = |level: &str| {
        let out = run(1, &img, &hole, &outside(&hole), &FillOptions { color_adaptation: color_level(level), ..Default::default() });
        let pairs = (0..W * (H - 1)).filter(|i| hole[*i] && i % W + 1 < W).flat_map(|i| [(i, i + 1), (i, i + W)]);
        pairs.map(|(a, b)| (out[a] - out[b]).abs()).fold(0.0, f32::max)
    };
    let (with, without) = (steps("default"), steps("none"));
    assert!(with < 0.9 * without, "{with} with colour adaptation, {without} without");
}

#[test]
fn it_falls_back_stops_and_takes_any_size() {
    let img = vec![0.5f32; W * H];
    let hole = square_hole();
    let (none, opts) = (vec![false; W * H], FillOptions::default());
    // Nothing to copy from: the fill of before.
    assert_eq!(run(1, &img, &hole, &none, &opts), fill(W, H, 1, &img, &hole, &none, &opts));
    let cancelled = Interrupt::cancel_only(&|| true);
    assert!(fill_pieces(W, H, 1, img, &hole, &outside(&hole), &opts, &cancelled).is_err());
    for (w, h) in [(1, 1), (1, 9), (9, 1), (3, 3), (8, 40), (25, 25)] {
        for every in [1, 2, 5] {
            let hole: Vec<bool> = (0..w * h).map(|i| i % every == 0).collect();
            let img: Vec<f32> = (0..w * h * 3).map(|i| (i % 7) as f32 / 7.0).collect();
            let out = fill_pieces(w, h, 3, img, &hole, &outside(&hole), &opts, &Interrupt::NONE).unwrap();
            assert!(out.len() == w * h * 3 && out.iter().all(|v| v.is_finite()), "{w} x {h}, every {every}");
        }
    }
}
