//! #31652: Touching Pointillize dot borders anti-alias smoothly over ~1 px for both small (< 32 px) and certified
//! (>= 32 px) cells, match across tile splits, keep dot interiors flat, and leave Crystallize unchanged.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::{Ctx, Image, cells, dot_blend_weight, lay_dot, mix_dot_colors, pointillize_direct};
use crate::{FilterParams, apply, apply_tiled};

/// 200 x 120 split into Red / Blue quadrants so neighbouring dots meet along both horizontal and
/// vertical slanted boundaries without sharing a colour.
fn quadrants_surface() -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.fill_rect(Rect::new(0, 0, 100, 60), &[1.0, 0.0, 0.0, 1.0]);
    s.fill_rect(Rect::new(100, 0, 200, 60), &[0.0, 0.0, 1.0, 1.0]);
    s.fill_rect(Rect::new(0, 60, 100, 120), &[0.0, 0.0, 1.0, 1.0]);
    s.fill_rect(Rect::new(100, 60, 200, 120), &[1.0, 0.0, 0.0, 1.0]);
    s
}

fn is_red(c: [f32; 4]) -> bool {
    c[0] > 0.85 && c[1] < 0.1 && c[2] < 0.1
}

fn is_blue(c: [f32; 4]) -> bool {
    c[2] > 0.85 && c[1] < 0.1 && c[0] < 0.1
}

fn is_red_blue_mix(c: [f32; 4]) -> bool {
    c[1] < 0.1 && c[0] >= 0.08 && c[2] >= 0.08 && c[0] <= 0.92 && c[2] <= 0.92
}

/// Widest run of mixed pixels between two dots that still counts as a border blended over about 1 px.
const MAX_BAND: usize = 3;

/// Count dot-to-dot crossings along `line`: a pure red pixel followed by a pure blue one (or the reverse), either
/// directly or through a contiguous run of mixed pixels. The run must hold only mixed pixels: a background pixel
/// or a return to the starting colour ends the search without a crossing. Returns the crossings and how many of
/// them went through a mixed band of at most `MAX_BAND` pixels; an over-wide band counts as a crossing only.
fn count_scan_crossings(line: &[[f32; 4]]) -> (usize, usize) {
    let (mut crossings, mut mixed) = (0usize, 0usize);
    let mut i = 1usize;
    while i < line.len() {
        let (a, b) = (line[i - 1], line[i]);
        if (is_red(a) && is_blue(b)) || (is_blue(a) && is_red(b)) {
            crossings += 1;
        } else if (is_red(a) || is_blue(a)) && is_red_blue_mix(b) {
            let from_red = is_red(a);
            let is_start = |c: [f32; 4]| if from_red { is_red(c) } else { is_blue(c) };
            let is_end = |c: [f32; 4]| if from_red { is_blue(c) } else { is_red(c) };
            let mut band = 0usize;
            let mut end = None;
            for (offset, &c) in line[i..].iter().enumerate() {
                if is_end(c) {
                    end = Some(i + offset);
                    break;
                }
                if is_start(c) || !is_red_blue_mix(c) {
                    break;
                }
                band += 1;
            }
            if let Some(end) = end {
                crossings += 1;
                if band <= MAX_BAND {
                    mixed += 1;
                }
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    (crossings, mixed)
}

#[test]
fn touching_dot_borders_anti_alias_for_small_and_large_cells() {
    let s = quadrants_surface();
    let r = s.content_bounds();
    let bg = [0.0, 1.0, 0.0, 1.0];

    for cell_size in [12.0, 50.0] {
        let out = apply(&s, &FilterParams::Pointillize { cell_size, seed: 3, background: bg }, r, r, None);
        let px = out.read_region(r);
        let (w, h) = (r.width() as usize, r.height() as usize);
        let at = |x: usize, y: usize| -> [f32; 4] {
            let i = (y * w + x) * 4;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };

        let mut crossings = 0usize;
        let mut mixed_crossings = 0usize;
        for y in 0..h {
            let row: Vec<_> = (0..w).map(|x| at(x, y)).collect();
            let (c, m) = count_scan_crossings(&row);
            crossings += c;
            mixed_crossings += m;
        }
        for x in 0..w {
            let col: Vec<_> = (0..h).map(|y| at(x, y)).collect();
            let (c, m) = count_scan_crossings(&col);
            crossings += c;
            mixed_crossings += m;
        }
        assert!(crossings >= 20, "cell {cell_size}: expected Red/Blue crossings ({crossings})");
        assert!(mixed_crossings * 10 >= crossings * 9, "cell {cell_size}: expected >=90% mixed crossings, got {mixed_crossings}/{crossings}");

        // Tiled execution matches single-pass output bit for bit.
        let tiled = apply_tiled(&s, &FilterParams::Pointillize { cell_size, seed: 3, background: bg }, r, r, None, 17, None);
        let a: Vec<u32> = px.iter().map(|v| v.to_bits()).collect();
        let b: Vec<u32> = tiled.read_region(r).into_iter().map(f32::to_bits).collect();
        assert_eq!(a, b, "cell {cell_size}: tile split changed pixels");
    }
}

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const PURPLE: [f32; 4] = [0.5, 0.0, 0.5, 1.0];

#[test]
fn crossing_counter_needs_a_contiguous_mixed_band() {
    // Directly touching dots, in both directions, including the last pixel pair of the line.
    assert_eq!(count_scan_crossings(&[RED, BLUE]), (1, 0));
    assert_eq!(count_scan_crossings(&[GREEN, BLUE, RED]), (1, 0));
    // Mixed bands, in both directions, with the crossing at the end of the line.
    assert_eq!(count_scan_crossings(&[RED, PURPLE, BLUE]), (1, 1));
    assert_eq!(count_scan_crossings(&[GREEN, BLUE, PURPLE, PURPLE, RED]), (1, 1));
    assert_eq!(count_scan_crossings(&[RED, PURPLE, BLUE, PURPLE, RED]), (2, 2));
    // A background pixel inside the band, or dots with background between them, are no crossing.
    assert_eq!(count_scan_crossings(&[RED, PURPLE, GREEN, BLUE]), (0, 0));
    assert_eq!(count_scan_crossings(&[RED, GREEN, BLUE]), (0, 0));
    assert_eq!(count_scan_crossings(&[RED, GREEN, PURPLE, BLUE]), (0, 0));
    // A return to the starting colour is no crossing; a band that ends the line is none either.
    assert_eq!(count_scan_crossings(&[RED, PURPLE, RED]), (0, 0));
    assert_eq!(count_scan_crossings(&[BLUE, PURPLE, PURPLE]), (0, 0));
    // An over-wide band is a crossing that did not blend within the accepted width.
    assert_eq!(count_scan_crossings(&[RED, PURPLE, PURPLE, PURPLE, BLUE]), (1, 1));
    assert_eq!(count_scan_crossings(&[RED, PURPLE, PURPLE, PURPLE, PURPLE, BLUE]), (1, 0));
}

#[test]
fn runner_up_share_fades_out_at_its_coverage_boundary() {
    // Not reaching the pixel, or 1 px or more shallower than the winner: the winner's colour stays.
    assert_eq!(dot_blend_weight(0.0, -0.5), None);
    assert_eq!(dot_blend_weight(2.0, 1.0), None);
    // Fully covering runner-up: the depth-based share, half at equal depth.
    assert_eq!(dot_blend_weight(3.0, 3.0), Some(0.5));
    assert_eq!(dot_blend_weight(3.5, 3.0), Some(0.75));
    // The weight of the winner rises continuously to 1 as the runner-up's depth crosses -0.5.
    let mut last = 0.0f32;
    for k in 0..=100 {
        let second = 0.5 - k as f32 * 0.0099999;
        let w = dot_blend_weight(0.0, second).unwrap_or(1.0);
        assert!(w >= last - 1e-6 && w <= 1.0, "w={w} second={second}");
        last = w;
    }
    let near = dot_blend_weight(0.0, -0.499).unwrap();
    assert!(near > 0.99, "{near}");
}

#[test]
fn transparent_winner_has_no_colour_step_at_the_runner_up_boundary() {
    // A transparent winner and an opaque red runner-up, half covering a pixel of an opaque black canvas.
    let pixel = |second: f32| {
        let mut canvas = [0.0, 0.0, 0.0, 1.0];
        let mut dot = [0.0; 4];
        lay_dot(&mut canvas, &mut dot, 0.0, dot_blend_weight(0.0, second).map(|w| (&RED[..], w)), true);
        canvas
    };
    let (reaching, gone) = (pixel(-0.499), pixel(-0.5));
    assert!(reaching.iter().zip(gone).all(|(a, b)| (a - b).abs() < 0.01), "{reaching:?} vs {gone:?}");
}

#[test]
fn dot_shares_of_a_pixel_stay_continuous_where_two_dots_swap() {
    // Dot A's share of the finished pixel: the winner's coverage times A's part of the dot colour.
    let share = |a: f32, b: f32| {
        let (win, second) = (a.max(b), a.min(b));
        let w = dot_blend_weight(win, second).unwrap_or(1.0);
        (win + 0.5).clamp(0.0, 1.0) * if a >= b { w } else { 1.0 - w }
    };
    // Move B from out of reach to well above A, with A partly and fully covering the pixel.
    for a in [-0.49f32, -0.25, 0.0, 0.25, 0.5, 2.0] {
        let mut last = share(a, -0.6);
        for k in 1..=4000 {
            let b = -0.6 + k as f32 * 0.001;
            let next = share(a, b);
            assert!((next - last).abs() < 0.01, "a={a} b={b}: {last} -> {next}");
            last = next;
        }
    }
}

#[test]
fn mixing_dots_ignores_the_hidden_colour_of_a_transparent_dot() {
    let mut red = [1.0, 0.0, 0.0, 1.0];
    mix_dot_colors(&mut red, &[0.0, 0.0, 1.0, 0.0], 0.5, true);
    assert_eq!(red, [1.0, 0.0, 0.0, 0.5]);
    // Equal alpha mixes the channels straight, as before.
    let mut a = [1.0, 0.0, 0.0, 0.5];
    mix_dot_colors(&mut a, &[0.0, 0.0, 1.0, 0.5], 0.5, true);
    assert_eq!(a, [0.5, 0.0, 0.5, 0.5]);
    // Both fully transparent: finite, no division by zero.
    let mut hidden = [1.0, 0.0, 0.0, 0.0];
    mix_dot_colors(&mut hidden, &[0.0, 0.0, 1.0, 0.0], 0.5, true);
    assert!(hidden.iter().all(|v| v.is_finite()));
    // Without an alpha channel the last channel is a colour.
    let mut rgb = [1.0, 0.0, 0.0];
    mix_dot_colors(&mut rgb, &[0.0, 0.0, 1.0], 0.5, false);
    assert_eq!(rgb, [0.5, 0.0, 0.5]);
}

type PointillizeFn = fn(&Image, Rect, &Ctx, f32, u32, [f32; 4]) -> Vec<f32>;

/// Opaque red and transparent stripes (with the given hidden colour), each 40 px wide.
fn translucent_source(r: Rect, hidden: [f32; 3]) -> Image {
    let mut image = Image::new(r, 4);
    for (i, px) in image.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = r.x0 + (i % r.width() as usize) as i32;
        *px = if (x / 40) % 2 == 0 { RED } else { [hidden[0], hidden[1], hidden[2], 0.0] };
    }
    image
}

#[test]
fn hidden_colour_of_transparent_dots_does_not_tint_visible_borders() {
    let r = Rect::new(0, 0, 200, 120);
    let ctx = Ctx { bounds: r, mode: ColorMode::Rgb, alpha: true };
    let blue = translucent_source(r, [0.0, 0.0, 1.0]);
    let black = translucent_source(r, [0.0, 0.0, 0.0]);
    for cell in [12.0, 50.0] {
        let paths: [(&str, PointillizeFn); 2] =
            [("direct", pointillize_direct), ("grid", |s, r, c, cell, seed, bg| cells::pointillize(s, r, c, cell, seed, bg).unwrap())];
        // A transparent and an opaque canvas: neither the dot borders nor the canvas edges may show it.
        for (path, run) in paths {
            for bg in [[0.0; 4], [0.0, 0.0, 0.0, 1.0]] {
                let (a, b) = (run(&blue, r, &ctx, cell, 3, bg), run(&black, r, &ctx, cell, 3, bg));
                let mut visible = 0;
                for (i, (pa, pb)) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).enumerate() {
                    // Only transparent dots hold the hidden colour, so visible samples may not depend on it.
                    if pa[3] <= 0.05 {
                        continue;
                    }
                    // The transparent stripes are where only a dot or the canvas can make a pixel visible.
                    visible += usize::from(((i % 200) / 40) % 2 == 1);
                    for c in 0..4 {
                        assert!((pa[c] - pb[c]).abs() <= 1e-6, "{path} cell {cell} {bg:?}: hidden colour changed pixel {i}: {pa:?} vs {pb:?}");
                    }
                }
                assert!(visible > 20, "{path} cell {cell} {bg:?}: only {visible} visible pixels on the transparent stripes");
            }
        }
    }
}
