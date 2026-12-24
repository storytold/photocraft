//! Pointillize: layers with transparency (#31649), the tint of the dots (#31650), their size and number (#31651) and the
//! borders between them (#31652).

use std::collections::HashSet;

use photocraft_color::{PixelFormat, SampleType};
use photocraft_raster::Surface;

use super::*;
use crate::{ColorMode, FilterParams, apply_tiled};

const WHITE: [f32; 4] = [1.0; 4];
const GRAY: [f32; 3] = [128.0 / 255.0; 3];

/// Pointillize over a picture that covers `area` with the colour `color(x, y)`.
fn dots_over(area: Rect, cell_size: f32, seed: u32, color: impl Fn(i32, i32) -> [f32; 3]) -> Vec<[f32; 3]> {
    let mut picture = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    for (x, y) in (area.y0..area.y1).flat_map(|y| (area.x0..area.x1).map(move |x| (x, y))) {
        picture.write_pixel(x, y, &color(x, y));
    }
    let params = FilterParams::Pointillize { cell_size, seed, background: WHITE };
    apply_tiled(&picture, &params, area, area, None, 256, Some(area)).read_region(area).as_chunks::<3>().0.to_vec()
}

/// A connected area of exactly one colour that is not the background.
struct Area {
    color: [f32; 3],
    pixels: Vec<usize>,
    width: usize,
}

fn areas(pixels: &[[f32; 3]], width: usize) -> Vec<Area> {
    let mut seen = vec![false; pixels.len()];
    let mut found = Vec::new();
    for start in 0..pixels.len() {
        if seen[start] || pixels[start] == WHITE[..3] {
            continue;
        }
        let (color, mut open, mut inside) = (pixels[start], vec![start], Vec::new());
        seen[start] = true;
        while let Some(at) = open.pop() {
            inside.push(at);
            let x = at % width;
            let next = [(x > 0).then(|| at - 1), (x + 1 < width).then_some(at + 1), at.checked_sub(width), Some(at + width).filter(|at| *at < pixels.len())];
            for next in next.into_iter().flatten() {
                if !seen[next] && pixels[next] == color {
                    seen[next] = true;
                    open.push(next);
                }
            }
        }
        let columns = || inside.iter().map(|at| at % width);
        let wide = columns().max().unwrap() - columns().min().unwrap() + 1;
        found.push(Area { color, width: wide, pixels: inside });
    }
    found
}

const SEEDS: std::ops::Range<u32> = 1..13;

/// The numbers of the issue: cell size, the smallest area it counts, dots in a block of 128 x 90 px, and background in %.
#[test]
fn there_are_as_many_dots_and_gaps_as_measured() {
    for (cell, smallest, count, gaps) in [(5, 3, 858.0, 8.0), (10, 12, 217.5, 16.5), (20, 40, 61.0, 10.0), (50, 200, 12.0, 9.5)] {
        let area = Rect::new(0, 0, 128, 90);
        let (mut dots, mut background) = (0, 0);
        for seed in SEEDS {
            let pixels = dots_over(area, cell as f32, seed, |_, _| GRAY);
            background += pixels.iter().filter(|pixel| **pixel == WHITE[..3]).count();
            let found = areas(&pixels, 128);
            assert!(found.iter().all(|dot| dot.width <= cell), "size {cell}: no dot is wider");
            dots += found.iter().filter(|dot| dot.pixels.len() >= smallest).count();
        }
        let runs = SEEDS.len() as f32;
        let (dots, background) = (dots as f32 / runs, background as f32 / runs / (128.0 * 90.0) * 100.0);
        assert!((dots / count - 1.0).abs() < 0.12, "size {cell}: {dots} dots, not {count}");
        assert!((background - gaps).abs() < 3.0, "size {cell}: {background} % background, not {gaps}");
    }
}

#[test]
fn every_channel_of_a_dot_has_its_own_shift() {
    let mut shifts: Vec<[f32; 3]> = Vec::new();
    for seed in SEEDS {
        let pixels = dots_over(Rect::new(0, 0, 128, 90), 10.0, seed, |_, _| GRAY);
        shifts.extend(areas(&pixels, 128).iter().filter(|dot| dot.pixels.len() >= 12).map(|dot| dot.color.map(|v| v * 255.0 - 128.0)));
    }
    let mean = |of: &dyn Fn(&[f32; 3]) -> f32| shifts.iter().map(of).sum::<f32>() / shifts.len() as f32;
    let deviation = [0, 1, 2].map(|c| mean(&|shift| shift[c] * shift[c]).sqrt());
    for c in 0..3 {
        assert!((22.0..30.0).contains(&deviation[c]), "channel {c}: {}", deviation[c]);
        assert!(shifts.iter().all(|shift| shift[c].abs() < 65.0), "channel {c}");
        let other = (c + 1) % 3;
        let together = mean(&|shift| shift[c] * shift[other]) / (deviation[c] * deviation[other]);
        assert!(together.abs() < 0.1, "channels {c} and {other} go their own way: {together}");
    }
}

/// From 125 on the dots show the colours of the picture as they are; a gray document only gets other grays.
#[test]
fn large_dots_are_not_tinted() {
    let colors = [GRAY, [1.0, 0.5, 0.0]];
    for cell in [125.0, 300.0] {
        let pixels = dots_over(Rect::new(0, 0, 640, 400), cell, 4, |x, _| colors[usize::from(x >= 320)]);
        let inside: Vec<_> = areas(&pixels, 640).into_iter().filter(|dot| dot.pixels.len() >= 200).map(|dot| dot.color).collect();
        assert!(!inside.is_empty() && inside.iter().all(|color| colors.contains(color)), "size {cell}: {inside:?}");
    }
    let area = Rect::new(0, 0, 90, 60);
    let ctx = Ctx { bounds: area, mode: ColorMode::Grayscale, alpha: false };
    let src = Image { rect: area, ch: 1, data: vec![0.5; 90 * 60] };
    let grays: HashSet<u32> = pointillize(&src, area, &ctx, 10.0, 4, WHITE).iter().map(|v| v.to_bits()).collect();
    assert!(grays.len() > 50, "the dots vary in gray");
}

/// Two dots that meet share a pixel of a mixed colour, unless their border runs exactly between two pixels.
#[test]
fn the_border_between_two_dots_is_smooth() {
    for cell in [12.0, 50.0] {
        let (mut hard, mut mixed) = (0, 0);
        for seed in SEEDS {
            let width = 300;
            let pixels = dots_over(Rect::new(0, 0, width as i32, 200), cell, seed, |_, _| GRAY);
            let mut inside = vec![None; pixels.len()];
            for (index, dot) in areas(&pixels, width).iter().enumerate().filter(|(_, dot)| dot.pixels.len() >= 12) {
                dot.pixels.iter().for_each(|at| inside[*at] = Some(index));
            }
            for row in inside.chunks_exact(width) {
                hard += row.windows(2).filter(|w| matches!(w, [Some(a), Some(b)] if a != b)).count();
                mixed += row.windows(3).filter(|w| matches!(w, [Some(a), None, Some(b)] if a != b)).count();
            }
        }
        assert!(mixed > 500 && hard * 10 < mixed, "size {cell}: {hard} hard borders and {mixed} mixed ones");
    }
}

/// The square of the issue on a transparent layer: gray on the left, orange on the right.
#[test]
fn a_layer_keeps_its_outline_and_shows_no_empty_colour() {
    let (canvas, square) = (Rect::new(0, 0, 200, 120), Rect::new(20, 20, 80, 80));
    let layer = |hidden: [f32; 4]| {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
        s.fill_rect(canvas, &hidden);
        s.fill_rect(square, &[128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
        s.fill_rect(Rect::new(50, 20, 80, 80), &[1.0, 128.0 / 255.0, 0.0, 1.0]);
        s
    };
    for (cell_size, seed) in [(10.0, 1), (10.0, 2), (3.0, 3), (40.0, 4), (300.0, 5)] {
        let params = FilterParams::Pointillize { cell_size, seed, background: WHITE };
        let run = |hidden, tile| apply_tiled(&layer(hidden), &params, canvas, canvas, None, tile, None);
        let out = run([0.0; 4], 256);
        for (x, y) in (0..120).flat_map(|y| (0..200).map(move |x| (x, y))) {
            let px = out.rgba(x, y);
            assert_eq!(px[3], if square.contains(x, y) { 1.0 } else { 0.0 }, "size {cell_size}: ({x}, {y})");
            // The darkest dot is gray 128 less the largest shift.
            assert!(px[3] == 0.0 || px[0] > 0.24, "size {cell_size}: ({x}, {y}) {px:?}");
        }
        let visible = |s: &Surface| s.read_region(square);
        assert!(visible(&run([0.0, 1.0, 0.0, 0.0], 256)) == visible(&out), "size {cell_size}: the colour of empty pixels does not show");
        assert!(run([0.0; 4], 37) == out, "size {cell_size}: tiles do not show");
    }
}
