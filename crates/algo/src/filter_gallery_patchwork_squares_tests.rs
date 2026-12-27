//! Filter Gallery > Patchwork: averaged, brightened squares with a line between them (#28851).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const W: usize = 45;

/// Runs Patchwork without relief over a `W` x `W` picture; returns interleaved RGBA.
fn run(square_size: f32, px: impl Fn(i32, i32) -> [f32; 4]) -> Vec<f32> {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in 0..W as i32 {
        for x in 0..W as i32 {
            s.write_pixel(x, y, &px(x, y));
        }
    }
    let mut e = GalleryEffect::new(GalleryFilter::Patchwork);
    e.set("squareSize", square_size);
    e.set("relief", 0.0);
    let b = Rect::new(0, 0, W as i32, W as i32);
    apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, b, b, None, 256, Some(b)).read_region(b)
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
