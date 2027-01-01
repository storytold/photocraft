//! Accented Edges on steps, an 8 px checker and a ramp (#28528).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 80, 80);

fn accent(source: &Surface, width: f32, brightness: f32, smoothness: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::AccentedEdges);
    e.set("edgeWidth", width);
    e.set("edgeBrightness", brightness);
    e.set("smoothness", smoothness);
    let params = FilterParams::FilterGallery { effects: vec![e] };
    apply_tiled(source, &params, B, B, None, tile, Some(B)).read_region(B)
}

#[test]
fn wider_rims_fill_the_checker_without_a_haze_in_the_middle() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for y in 0..10 {
        for x in 0..10 {
            if (x + y) % 2 == 1 {
                s.fill_rect(Rect::new(8 * x, 8 * y, 8 * x + 8, 8 * y + 8), &[1.0]);
            }
        }
    }
    let white = |out: &[f32]| out.iter().filter(|&&v| v == 1.0).count();
    let thin = accent(&s, 1.0, 38.0, 5.0, 80);
    let usual = accent(&s, 2.0, 38.0, 5.0, 80);
    let wide = accent(&s, 14.0, 38.0, 5.0, 80);
    let dark = accent(&s, 2.0, 0.0, 5.0, 80);
    assert!(usual.iter().all(|&v| v == 0.0 || v == 1.0));
    assert_eq!(usual[20 * 80 + 20], 0.0);
    assert!(white(&thin) < white(&usual) && white(&usual) < white(&wide));
    assert!(white(&wide) * 100 > wide.len() * 98);
    assert!(white(&dark) < dark.len() / 2);
}

#[test]
fn smoothing_moves_the_corner_in_but_leaves_the_straight_rim_bright() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    s.fill_rect(Rect::new(24, 24, 56, 56), &[0.5]);
    let square = accent(&s, 2.0, 38.0, 1.0, 80);
    let rounded = accent(&s, 2.0, 38.0, 15.0, 80);
    let diagonal = |v: &[f32]| (20..40).find(|&x| v[x * 80 + x] == 1.0).expect("bright corner");
    assert!(diagonal(&rounded) > diagonal(&square));
    for out in [square, rounded] {
        assert_eq!(out[40 * 80..41 * 80].iter().filter(|&&v| v == 1.0).count(), 4);
    }
    assert!(accent(&s, 14.0, 38.0, 15.0, 80) == accent(&s, 14.0, 38.0, 15.0, 13));
}

#[test]
fn equal_peaks_make_no_rim_and_a_bright_rim_keeps_hue_and_alpha() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    s.fill_rect(B, &[0.8, 0.2, 0.2, 0.5]);
    s.fill_rect(Rect::new(28, 0, 56, 80), &[0.2, 0.8, 0.2, 1.0]);
    s.fill_rect(Rect::new(56, 0, 80, 80), &[0.0, 0.0, 0.0, 0.25]);
    let src = s.read_region(B);
    let out = accent(&s, 2.0, 38.0, 5.0, 80);
    for (i, (a, b)) in src.as_chunks::<4>().0.iter().zip(out.as_chunks::<4>().0).enumerate() {
        assert_eq!(a[3], b[3]);
        match i % 80 {
            55 => assert!(b[1] == 1.0 && (b[0] - 0.25).abs() < 0.01 && b[0] == b[2]),
            56 => assert_eq!(&b[..3], &[1.0; 3]),
            _ => assert_eq!(a, b),
        }
    }
}

#[test]
fn brighter_rims_lift_a_shallow_ramp_more() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for x in 0..80 {
        s.fill_rect(Rect::new(x, 0, x + 1, 80), &[(x + 80) as f32 / 255.0]);
    }
    let src = s.read_region(B);
    let usual = accent(&s, 2.0, 38.0, 5.0, 80);
    let bright = accent(&s, 2.0, 50.0, 5.0, 80);
    for x in 10..70 {
        assert!(src[x] < usual[x] && usual[x] < bright[x] && bright[x] - src[x] < 0.1);
    }
}

/// Runs the effects in a stack over `area`, which is also the canvas.
fn stack(source: &Surface, effects: Vec<GalleryEffect>, area: Rect) -> Vec<f32> {
    let params = FilterParams::FilterGallery { effects };
    apply_tiled(source, &params, area, area, None, 64, Some(area)).read_region(area)
}

#[test]
fn a_rim_reaches_the_canvas_border_after_a_cutout() {
    let cutout = || GalleryEffect::new(GalleryFilter::Cutout);
    let accented = || GalleryEffect::new(GalleryFilter::AccentedEdges);
    // The shape touches the top and bottom border, and the smaller canvas has little room beside the median window.
    for size in [80, 24] {
        let area = Rect::new(0, 0, size, size);
        let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
        s.fill_rect(Rect::new(0, 0, size / 2, size), &[0.7]);
        let plain = stack(&s, vec![cutout()], area);
        let rimmed = stack(&s, vec![cutout(), accented()], area);
        assert!(plain != rimmed, "size {size}");
        let row = |v: &[f32], y: i32| v[(y * size) as usize..((y + 1) * size) as usize].to_vec();
        for y in 0..size {
            assert_eq!(row(&rimmed, y), row(&rimmed, size / 2), "size {size} row {y}");
        }
    }
}

#[test]
fn the_last_coordinates_of_a_document_work() {
    // A step in a 16 px area gives the same rim wherever the area lies, also where the padded window would pass i32::MAX.
    let run = |area: Rect, smoothness: f32| {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
        s.fill_rect(area, &[0.2]);
        s.fill_rect(Rect::new(area.x0 + 8, area.y0, area.x1, area.y1), &[0.8]);
        let mut e = GalleryEffect::new(GalleryFilter::AccentedEdges);
        e.set("smoothness", smoothness);
        let params = FilterParams::FilterGallery { effects: vec![e] };
        apply_tiled(&s, &params, area, area, None, 256, Some(area)).read_region(area)
    };
    for smoothness in [1.0, 5.0, 15.0] {
        let home = run(Rect::new(0, 0, 16, 16), smoothness);
        assert!(home.iter().any(|&v| v != 0.2 && v != 0.8), "smoothness {smoothness}: a rim");
        for start in [i32::MIN, i32::MAX - 16] {
            for area in [Rect::new(0, start, 16, start + 16), Rect::new(start, 0, start + 16, 16)] {
                assert_eq!(run(area, smoothness), home, "{area:?}, smoothness {smoothness}");
            }
        }
    }
}

#[test]
fn a_rim_does_not_darken_what_is_brighter_than_white() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    s.fill_rect(Rect::new(0, 0, 40, 80), &[2.0, 1.0, 0.5]);
    let mut e = GalleryEffect::new(GalleryFilter::AccentedEdges);
    e.set("edgeBrightness", 38.0);
    let out = stack(&s, vec![e], B);
    for y in 0..80 {
        for x in 0..40 {
            assert_eq!(&out[(y * 80 + x) * 3..][..2], &[1.0, 1.0], "({x}, {y})");
        }
    }
}
