//! Glowing Edges: Smoothness removes small details without softening the edges that remain.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::artistic::GalleryEffect;
use crate::{FilterParams, GalleryFilter, apply_tiled};

const SIZE: i32 = 64;

/// Red channel of Glowing Edges over a dim shape (where `lit` is true) on black.
fn glow(smoothness: f32, tile: i32, lit: impl Fn(i32, i32) -> bool) -> Vec<f32> {
    let b = Rect::new(0, 0, SIZE, SIZE);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in 0..SIZE {
        for x in 0..SIZE {
            let v = if lit(x, y) { 0.25 } else { 0.0 };
            s.write_pixel(x, y, &[v, v, v, 1.0]);
        }
    }
    let mut e = GalleryEffect::new(GalleryFilter::GlowingEdges);
    e.set("smoothness", smoothness);
    let fp = FilterParams::FilterGallery { effects: vec![e] };
    let out = apply_tiled(&s, &fp, b, b, None, tile, Some(b)).read_region(b);
    assert!(out.chunks_exact(4).all(|p| p[3] == 1.0), "alpha changed");
    out.chunks_exact(4).map(|p| p[0]).collect()
}

fn peak(v: &[f32]) -> f32 {
    v.iter().copied().fold(0.0, f32::max)
}

#[test]
fn a_long_straight_edge_is_the_same_at_every_smoothness() {
    let step = |x: i32, _: i32| x >= 32;
    let one = glow(1.0, 256, step);
    assert!(peak(&one) > 0.1);
    for smoothness in [5.0, 15.0] {
        let other = glow(smoothness, 256, step);
        let worst = one.iter().zip(&other).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(worst < 1e-4, "smoothness {smoothness} moved the edge by {worst}");
    }
}

#[test]
fn smoothness_drops_lines_narrower_than_about_half_its_size() {
    let line = |width: i32| move |x: i32, _: i32| (30..30 + width).contains(&x);
    assert!(peak(&glow(1.0, 256, line(1))) > 0.1);
    assert!(peak(&glow(5.0, 256, line(1))) < 1e-4);
    assert!(peak(&glow(5.0, 256, line(3))) > 0.1);
    assert!(peak(&glow(15.0, 256, line(3))) < 1e-4);
    assert!(peak(&glow(15.0, 256, line(8))) > 0.1);
}

#[test]
fn higher_smoothness_cuts_corners_more_and_the_border_makes_no_edge() {
    let square = |x: i32, y: i32| (16..48).contains(&x) && (16..48).contains(&y);
    let corner = |smoothness: f32| {
        let out = glow(smoothness, 256, square);
        (8..16).flat_map(|y| (8..16).map(move |x| (y * SIZE + x) as usize)).map(|i| out[i]).sum::<f32>()
    };
    let (none, some, more) = (corner(1.0), corner(5.0), corner(15.0));
    assert!(none > some && some > more, "{none} {some} {more}");

    // A square in the image's own corner: the two sides on the border stay dark.
    let at_border = glow(15.0, 256, |x, y| x < 32 && y < 32);
    assert!(at_border[0] < 1e-4 && at_border[16] < 1e-4);

    let whole = glow(15.0, 256, square);
    let tiled = glow(15.0, 16, square);
    assert!(whole.iter().zip(&tiled).all(|(a, b)| (a - b).abs() < 1e-3));
}
