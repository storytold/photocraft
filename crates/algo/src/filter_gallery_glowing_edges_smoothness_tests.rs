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
    assert!(out.as_chunks::<4>().0.iter().all(|p| p[3] == 1.0), "alpha changed");
    out.as_chunks::<4>().0.iter().map(|p| p[0]).collect()
}

fn peak(v: &[f32]) -> f32 {
    v.iter().copied().fold(0.0, f32::max)
}

/// Glowing Edges at `smoothness` over a shape on black with a different alpha at every pixel:
/// the source alphas and the output's.
fn alphas(smoothness: f32) -> (Vec<f32>, Vec<f32>) {
    let b = Rect::new(0, 0, SIZE, SIZE);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in 0..SIZE {
        for x in 0..SIZE {
            let v = if (16..48).contains(&x) && (16..48).contains(&y) { 0.25 } else { 0.0 };
            let a = 0.25 + 0.75 * ((x * 7 + y * 13) % 16) as f32 / 15.0;
            s.write_pixel(x, y, &[v, v, v, a]);
        }
    }
    let mut e = GalleryEffect::new(GalleryFilter::GlowingEdges);
    e.set("smoothness", smoothness);
    let fp = FilterParams::FilterGallery { effects: vec![e] };
    let src = s.read_region(b);
    let out = apply_tiled(&s, &fp, b, b, None, 256, Some(b)).read_region(b);
    (src.as_chunks::<4>().0.iter().map(|p| p[3]).collect(), out.as_chunks::<4>().0.iter().map(|p| p[3]).collect())
}

#[test]
fn smoothness_leaves_a_partly_transparent_alpha_as_it_was() {
    for smoothness in [1.0, 5.0, 15.0] {
        let (src, out) = alphas(smoothness);
        assert!(src.iter().any(|&a| a < 1.0));
        assert_eq!(src, out, "smoothness {smoothness} changed alpha");
    }
}

#[test]
fn the_median_keeps_a_whole_halo_at_the_limit_of_the_coordinates() {
    use crate::artistic_fx::run;
    use crate::{Ctx, Image};

    // The same 16 x 16 picture, once at the origin and once at the limit of the coordinates.
    let glow_at = |area: Rect| {
        let mut src = Image::new(area, 4);
        for (i, p) in src.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let v = if (4..12).contains(&(i % 16)) && (4..12).contains(&(i / 16)) { 0.25 } else { 0.0 };
            p.copy_from_slice(&[v, v, v, 1.0]);
        }
        let mut e = GalleryEffect::new(GalleryFilter::GlowingEdges);
        e.set("smoothness", 5.0);
        let ctx = Ctx { bounds: area, mode: ColorMode::Rgb, alpha: true };
        run(&[e], &src, area, &ctx)
    };
    let want = glow_at(Rect::new(0, 0, 16, 16));
    let got = glow_at(Rect::new(0, i32::MAX - 16, 16, i32::MAX));
    assert_eq!(got.len(), 16 * 16 * 4);
    assert!(got.as_chunks::<4>().0.iter().any(|p| p[0] > 0.1), "the shape makes no edge");
    assert_eq!(got, want);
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
    // Where the line first crosses the diagonal into the corner: further in the more it is cut.
    let corner = |smoothness: f32| {
        let out = glow(smoothness, 256, square);
        (8..32).find(|&i| out[(i * SIZE + i) as usize] > 0.1).expect("no line across the corner")
    };
    let (none, some, more) = (corner(1.0), corner(5.0), corner(15.0));
    assert!(none < some && some < more, "{none} {some} {more}");

    // A square in the image's own corner: the two sides on the border stay dark.
    let at_border = glow(15.0, 256, |x, y| x < 32 && y < 32);
    assert!(at_border[0] < 1e-4 && at_border[16] < 1e-4);

    let whole = glow(15.0, 256, square);
    let tiled = glow(15.0, 16, square);
    assert!(whole.iter().zip(&tiled).all(|(a, b)| (a - b).abs() < 1e-3));
}
