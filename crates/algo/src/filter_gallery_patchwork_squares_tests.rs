//! Filter Gallery > Patchwork: averaged, brightened squares with a line between them (#28851).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{Ctx, FilterParams, GalleryEffect, GalleryFilter, Image, apply_tiled, working_bytes};

const W: usize = 45;

/// Runs Patchwork without relief over a `W` x `W` picture; returns interleaved RGBA.
fn run(square_size: f32, px: impl Fn(i32, i32) -> [f32; 4]) -> Vec<f32> {
    let b = Rect::new(0, 0, W as i32, W as i32);
    run_in(vec![patchwork(square_size)], b, b, px)
}

/// A Patchwork effect without relief.
fn patchwork(square_size: f32) -> GalleryEffect {
    let mut e = GalleryEffect::new(GalleryFilter::Patchwork);
    e.set("squareSize", square_size);
    e.set("relief", 0.0);
    e
}

/// Runs a stack over `area` of the picture `pic` (the filter's bounds are `area` as well);
/// returns the interleaved RGBA of `area`.
fn run_in(effects: Vec<GalleryEffect>, pic: Rect, area: Rect, px: impl Fn(i32, i32) -> [f32; 4]) -> Vec<f32> {
    run_with(effects, pic, area, area, px)
}

/// [`run_in`] over the whole picture on a canvas that starts at the origin, so the squares are
/// counted from there and not from the corner of the picture.
fn run_on_canvas(effects: Vec<GalleryEffect>, pic: Rect, px: impl Fn(i32, i32) -> [f32; 4]) -> Vec<f32> {
    run_with(effects, pic, pic, Rect::new(0, 0, pic.x1, pic.y1), px)
}

/// Runs a stack over `area` of the picture `pic` with the filter bounds `bounds`.
fn run_with(effects: Vec<GalleryEffect>, pic: Rect, area: Rect, bounds: Rect, px: impl Fn(i32, i32) -> [f32; 4]) -> Vec<f32> {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in pic.y0..pic.y1 {
        for x in pic.x0..pic.x1 {
            s.write_pixel(x, y, &px(x, y));
        }
    }
    apply_tiled(&s, &FilterParams::FilterGallery { effects }, area, bounds, None, 256, Some(pic)).read_region(area)
}

/// The first channel at document position `(x, y)` of `out`, which covers `area`.
fn red_at(out: &[f32], area: Rect, x: i32, y: i32) -> f32 {
    out[((y - area.y0) as usize * area.width() as usize + (x - area.x0) as usize) * 4]
}

fn at(out: &[f32], x: usize, y: usize) -> &[f32] {
    &out[(y * W + x) * 4..][..4]
}

#[test]
fn lines_repeat_every_square_size_plus_five() {
    for (square_size, period) in [(0.0, 5), (4.0, 9), (10.0, 15)] {
        let out = run(square_size, |_, _| [0.5, 0.5, 0.5, 1.0]);
        let mid = period / 2;
        for x in 0..W {
            let centre = at(&out, x / period * period + mid, mid)[0];
            // The line reaches a sixth of the square to each side of a boundary.
            let from_left = (x % period) as f32 + 0.5;
            let on_line = from_left.min(period as f32 - from_left) < period as f32 / 6.0;
            assert_eq!(at(&out, x, mid)[0] < centre - 0.01, on_line, "size {square_size}, column {x}");
        }
    }
}

#[test]
fn a_square_mixes_the_colours_it_covers() {
    let out = run(4.0, |x, _| if x % 2 == 0 { [0.0, 0.0, 0.0, 1.0] } else { [1.0, 1.0, 1.0, 1.0] });
    let v = at(&out, 4, 4)[0];
    assert!(v > 0.4 && v < 0.9, "{v}");
}

#[test]
fn squares_are_brightened() {
    let centre = |v: f32| at(&run(4.0, |_, _| [v, v, v, 1.0]), 4, 4)[0];
    let black = centre(0.0);
    assert!(black > 0.02 && black < 0.1, "{black}");
    assert!(centre(0.25) > 0.35);
    assert!(centre(0.5) > 0.65);
    assert!(centre(1.0) > 0.95);
}

#[test]
fn colours_keep_their_hue_and_alpha() {
    let out = run(4.0, |_, _| [0.6, 0.2, 0.2, 0.5]);
    let p = at(&out, 4, 4);
    assert!(p[0] > 0.7, "{p:?}");
    assert!((p[1] / p[0] - 1.0 / 3.0).abs() < 1e-3 && (p[2] - p[1]).abs() < 1e-3, "{p:?}");
    assert!((p[3] - 0.5).abs() < 1e-3, "{p:?}");
}

#[test]
fn a_square_cut_by_the_picture_edge_is_not_darkened() {
    // 7 px squares leave a 3 px strip at the right edge of the 45 px picture.
    let out = run(2.0, |_, _| [0.5, 0.5, 0.5, 1.0]);
    let (whole, cut) = (at(&out, 3, 3)[0], at(&out, 44, 3)[0]);
    assert!((whole - cut).abs() < 0.03, "{whole} {cut}");
}

#[test]
fn a_square_cut_by_the_picture_edge_averages_only_the_picture() {
    // The 3 px strip at the right edge holds two black columns and one white one: its mean is
    // a third. Repeating the white edge column over the missing 4 px would give about 0.71.
    let third = 1.0 / 3.0;
    let out = run(2.0, |x, _| match x {
        42 | 43 => [0.0, 0.0, 0.0, 1.0],
        44 => [1.0, 1.0, 1.0, 1.0],
        _ => [0.5, 0.5, 0.5, 1.0],
    });
    // The same picture with the strip filled with its mean has the same grid and variation.
    let expected = run(2.0, |x, _| if x < 42 { [0.5, 0.5, 0.5, 1.0] } else { [third, third, third, 1.0] });
    for x in [43, 44] {
        let (got, want) = (at(&out, x, 3)[0], at(&expected, x, 3)[0]);
        assert!((got - want).abs() < 0.01, "column {x}: {got} {want}");
    }
}

#[test]
fn transparent_pixels_do_not_darken_a_square() {
    // The layer ends five columns into the 9 px square that starts at column 18.
    let out = run(4.0, |x, _| if x < 23 { [0.5, 0.5, 0.5, 1.0] } else { [0.0; 4] });
    let (whole, edge) = (at(&out, 4, 4)[0], at(&out, 22, 4)[0]);
    assert!((whole - edge).abs() < 0.03, "{whole} {edge}");
}

#[test]
fn a_picture_away_from_the_origin_keeps_the_grid_and_the_edge_average() {
    // 7 px squares are counted from the corner of the picture at column 12, so the last one begins at
    // column 54 and holds three columns: two black and one white, a third on average.
    let third = 1.0 / 3.0;
    let pic = Rect::new(12, 12, 12 + W as i32, 12 + W as i32);
    let out = run_in(vec![patchwork(2.0)], pic, pic, |x, _| match x {
        54 | 55 => [0.0, 0.0, 0.0, 1.0],
        56 => [1.0, 1.0, 1.0, 1.0],
        _ => [0.5, 0.5, 0.5, 1.0],
    });
    let expected = run_in(vec![patchwork(2.0)], pic, pic, |x, _| if x < 54 { [0.5, 0.5, 0.5, 1.0] } else { [third, third, third, 1.0] });
    for x in [55, 56] {
        let (got, want) = (red_at(&out, pic, x, 17), red_at(&expected, pic, x, 17));
        assert!((got - want).abs() < 0.01, "column {x}: {got} {want}");
    }
}

#[test]
fn bounds_smaller_than_the_picture_limit_the_average() {
    // The bounds cover columns 12 to 39, and 5 px squares are counted from their corner: the last
    // square begins at 37 and holds three of them, two black and one white. The white columns 40
    // and 41 lie outside the bounds and must not count.
    let third = 1.0 / 3.0;
    let pic = Rect::new(0, 0, W as i32, W as i32);
    let area = Rect::new(12, 12, 40, 40);
    let out = run_in(vec![patchwork(0.0)], pic, area, |x, _| match x {
        39..=41 => [1.0, 1.0, 1.0, 1.0],
        37 | 38 => [0.0, 0.0, 0.0, 1.0],
        _ => [0.5, 0.5, 0.5, 1.0],
    });
    let expected = run_in(vec![patchwork(0.0)], pic, area, |x, _| if (37..40).contains(&x) { [third, third, third, 1.0] } else { [0.5, 0.5, 0.5, 1.0] });
    for x in [37, 38] {
        let (got, want) = (red_at(&out, area, x, 17), red_at(&expected, area, x, 17));
        assert!((got - want).abs() < 0.01, "column {x}: {got} {want}");
    }
}

#[test]
fn a_stack_with_a_cutout_ignores_transparent_pixels() {
    // A Cutout makes the stack global, so the squares run from the prepared stack: Patchwork before
    // the Cutout runs when the stack is prepared, after it for each tile. The layer ends five
    // columns into the 9 px square that starts at column 18.
    let b = Rect::new(0, 0, W as i32, W as i32);
    for patchwork_first in [true, false] {
        let mut effects = vec![GalleryEffect::new(GalleryFilter::Cutout), patchwork(4.0)];
        if patchwork_first {
            effects.reverse();
        }
        let out = run_in(effects, b, b, |x, _| if x < 23 { [0.5, 0.5, 0.5, 1.0] } else { [0.0; 4] });
        let (whole, edge) = (red_at(&out, b, 4, 4), red_at(&out, b, 22, 4));
        assert!((whole - edge).abs() < 0.03, "patchwork first {patchwork_first}: {whole} {edge}");
        // The squares are brightened too, so a skipped Patchwork (the 0.5 source) cannot pass.
        assert!(whole > 0.6, "patchwork first {patchwork_first}: {whole}");
    }
}

#[test]
fn a_picture_far_from_the_origin_still_gets_its_squares() {
    // Past 2^23 a float cannot hold `x + 0.5`, so a square taken from it could be the next one.
    // The 5 px squares alternate black and white; each pixel must show its own square's colour.
    let x0 = 1 << 23;
    let pic = Rect::new(x0, 0, x0 + 30, 12);
    let white = |x: i32| x.div_euclid(5) % 2 == 0;
    let out = run_on_canvas(vec![patchwork(0.0)], pic, |x, _| if white(x) { [1.0; 4] } else { [0.0, 0.0, 0.0, 1.0] });
    for x in pic.x0..pic.x1 {
        let v = red_at(&out, pic, x, 6);
        assert_eq!(v > 0.5, white(x), "column {x}: {v}");
    }
}

#[test]
fn the_grid_line_is_found_far_from_the_origin() {
    // Past 2^23 the centre of a pixel is not a float. Each square's first and last pixel lie on the
    // line (5 px squares: its half width is 5/6), so both are darker than the square's middle.
    let x0 = 1 << 23;
    let pic = Rect::new(x0, 0, x0 + 30, 12);
    let out = run_on_canvas(vec![patchwork(0.0)], pic, |_, _| [0.5, 0.5, 0.5, 1.0]);
    // The squares start at x0 + 2 (8388610 is a multiple of 5).
    for first in [x0 + 2, x0 + 7, x0 + 12] {
        let middle = red_at(&out, pic, first + 2, 6);
        for edge in [first, first + 4] {
            let v = red_at(&out, pic, edge, 6);
            assert!(v < middle - 0.01, "column {edge}: {v} {middle}");
        }
    }
}

#[test]
fn hidden_colour_that_is_not_finite_stays_out_of_the_average() {
    let b = Rect::new(0, 0, W as i32, W as i32);
    let pic = |hidden: f32| move |x: i32, _: i32| if x == 5 { [hidden, hidden, hidden, 0.0] } else { [0.5, 0.5, 0.5, 1.0] };
    let clean = run_in(vec![patchwork(4.0)], b, b, pic(0.0));
    for hidden in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let out = run_in(vec![patchwork(4.0)], b, b, pic(hidden));
        for x in [2, 4, 6] {
            let (got, want) = (red_at(&out, b, x, 4), red_at(&clean, b, x, 4));
            assert!(got.is_finite() && (got - want).abs() < 0.01, "{hidden}, column {x}: {got} {want}");
        }
    }
}

#[test]
fn windows_at_the_ends_of_the_coordinate_range_have_their_squares() {
    // The squares are counted from the origin. The first square of a window at the start of the range
    // begins before the smallest `i32`, and the last one at the end of it ends past the largest.
    // Bounds that start below zero put the end of the range more than an `i32` from their corner.
    for (x0, corner) in [(i32::MIN, 0), (i32::MAX - 12, 0), (i32::MAX - 12, -100), (i32::MIN, 100)] {
        let rect = Rect::new(x0, 0, x0 + 12, 12);
        let ctx = Ctx { bounds: Rect::new(corner, 0, corner + 12, 12), mode: ColorMode::Rgb, alpha: true };
        let mut img = Image::new(rect, 4);
        img.data.iter_mut().for_each(|v| *v = 0.5);
        let out = crate::artistic_fx::run(&[patchwork(0.0)], &img, rect, &ctx);
        assert!(out.iter().step_by(4).all(|&v| v > 0.6 && v < 1.0), "window at {x0}, bounds at {corner}");
    }
}

#[test]
fn a_cutout_stack_is_charged_for_the_patchwork_it_prepares() {
    let area = Rect::new(0, 0, 2000, 2000);
    let cutout = GalleryEffect::new(GalleryFilter::Cutout);
    let bytes = |effects: Vec<GalleryEffect>| working_bytes(&FilterParams::FilterGallery { effects }, area, area, 4);
    let plain = bytes(vec![cutout.clone()]);
    // Before the last Cutout the Patchwork runs over the whole picture while the stack is prepared.
    assert!(bytes(vec![patchwork(0.0), cutout.clone()]) > plain);
    // After it, the tiles run it over their own windows.
    assert!(bytes(vec![cutout, patchwork(0.0)]) >= plain);
}
