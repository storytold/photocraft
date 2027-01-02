//! Coloured hatching is confined to edges and controlled by pressure (#28458).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(-8, 0, 184, 64);

fn draw(s: &Surface, e: &GalleryEffect, tile: i32) -> Vec<f32> {
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e.clone()] }, B, B, None, tile, Some(B)).read_region(B)
}

fn patches() -> Surface {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(B, &[0.8, 0.2, 0.2, 0.5]);
    s.fill_rect(Rect::new(88, 0, 184, 64), &[0.2, 0.2, 0.8, 1.0]);
    s
}

#[test]
fn no_pressure_shows_only_the_paper_at_each_brightness() {
    let s = patches();
    let mut e = GalleryEffect::new(GalleryFilter::ColoredPencil);
    e.set("strokePressure", 0.0);
    for value in [0.0, 25.0, 50.0] {
        e.set("paperBrightness", value);
        let out = draw(&s, &e, 192);
        assert!(out.as_chunks::<4>().0.iter().all(|p| p[..3].iter().all(|v| (v - value / 50.0).abs() < 0.003)));
    }
    e.background = [0.0, 0.0, 1.0, 1.0];
    let out = draw(&s, &e, 192);
    assert!(out.as_chunks::<4>().0.iter().all(|p| p[2] > 0.99 && p[0] == 0.0 && p[1] == 0.0));
}

#[test]
fn a_background_that_rounds_to_white_gives_the_same_paper_as_exact_white() {
    let s = patches();
    let mut e = GalleryEffect::new(GalleryFilter::ColoredPencil);
    e.set("strokePressure", 0.0);
    for value in [0.0, 25.0, 50.0] {
        e.set("paperBrightness", value);
        e.background = [1.0, 1.0, 1.0, 1.0];
        let white = draw(&s, &e, 192);
        e.background = [0.9999997, 1.0, 1.0, 1.0];
        assert!(draw(&s, &e, 192) == white, "brightness {value}");
    }
}

#[test]
fn a_tinted_background_keeps_its_earlier_paper_range() {
    let s = patches();
    let mut e = GalleryEffect::new(GalleryFilter::ColoredPencil);
    e.set("strokePressure", 0.0);
    e.background = [0.0, 0.0, 1.0, 1.0];
    for (value, blue) in [(0.0, 0.7), (25.0, 0.85), (50.0, 1.0)] {
        e.set("paperBrightness", value);
        let out = draw(&s, &e, 192);
        assert!(out.as_chunks::<4>().0.iter().all(|p| (p[2] - blue).abs() < 0.003 && p[0] == 0.0 && p[1] == 0.0));
    }
}

#[test]
fn opposite_sides_of_the_edge_keep_their_own_pigment_and_alpha() {
    let s = patches();
    let input = s.read_region(B);
    let out = draw(&s, &GalleryEffect::new(GalleryFilter::ColoredPencil), 192);
    let mut red = 0;
    let mut blue = 0;
    for (i, p) in out.as_chunks::<4>().0.iter().enumerate() {
        let x = i % 192;
        assert_eq!(p[3], input[i * 4 + 3]);
        if !(80..112).contains(&x) {
            assert!(p[..3].iter().all(|v| (v - 0.5).abs() < 0.003));
        } else if x < 96 {
            red += usize::from(p[0] > p[2] + 0.12);
        } else {
            blue += usize::from(p[2] > p[0] + 0.12);
        }
    }
    assert!(red > 16 && blue > 16, "{red} {blue}");
}

#[test]
fn colour_stored_under_transparency_does_not_change_the_visible_pixels() {
    let layer = |hidden_colour: [f32; 3]| {
        let mut s = Surface::new(PixelFormat::RGBA32F);
        s.fill_rect(B, &[hidden_colour[0], hidden_colour[1], hidden_colour[2], 0.0]);
        s.fill_rect(Rect::new(88, 0, 184, 64), &[0.8, 0.2, 0.2, 1.0]);
        s
    };
    for width in [4.0, 24.0] {
        let mut e = GalleryEffect::new(GalleryFilter::ColoredPencil);
        e.set("pencilWidth", width);
        let black = draw(&layer([0.0; 3]), &e, 192);
        let red = draw(&layer([0.8, 0.2, 0.2]), &e, 192);
        let (black, red) = (black.as_chunks::<4>().0, red.as_chunks::<4>().0);
        let mut visible = 0;
        for (a, b) in black.iter().zip(red) {
            if a[3] > 0.0 {
                visible += 1;
                assert!(a == b, "width {width}: {a:?} against {b:?}");
            }
        }
        assert!(visible > 0);
    }
}

#[test]
fn a_wide_pencil_keeps_more_tone_and_crosses_tiles_in_grayscale() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    s.fill_rect(Rect::new(88, 0, 184, 64), &[1.0]);
    let tone = |width| {
        let mut e = GalleryEffect::new(GalleryFilter::ColoredPencil);
        e.set("pencilWidth", width);
        let out = draw(&s, &e, 192);
        if width == 24.0 {
            assert!(out == draw(&s, &e, 29));
        }
        out.iter().map(|v| (v - 0.5).abs()).sum::<f32>() / out.len() as f32
    };
    let (thin, normal, wide) = (tone(1.0), tone(4.0), tone(24.0));
    assert!(thin < normal && normal < 0.05 && wide > normal + 0.07, "{thin} {normal} {wide}");
}

#[test]
fn float_colour_outliers_leave_distant_strokes_and_paper_unchanged() {
    let mut s = Surface::new(PixelFormat::RGBA32F);
    s.fill_rect(B, &[0.25, 0.25, 0.25, 1.0]);
    s.fill_rect(Rect::new(88, 0, 184, 64), &[0.75, 0.75, 0.75, 1.0]);
    let e = GalleryEffect::new(GalleryFilter::ColoredPencil);
    let clean = draw(&s, &e, 96);
    let row_len = B.width() as usize * 4;
    // Compare from x = 16 onward, including the edge and both flat areas.
    let start = (16 - B.x0) as usize * 4;
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e20, -1e20] {
        s.write_pixel(0, 8, &[value, value, value, 1.0]);
        for tile in [96, 16] {
            let out = draw(&s, &e, tile);
            for (y, (actual, expected)) in out.chunks_exact(row_len).zip(clean.chunks_exact(row_len)).enumerate() {
                assert!(actual[start..] == expected[start..], "{value} affected row {y} with tile size {tile}");
            }
        }
    }
}

#[test]
fn flat_float_colours_at_and_beyond_the_edge_sample_cap_show_only_paper() {
    let mut s = Surface::new(PixelFormat::RGBA32F);
    let mut e = GalleryEffect::new(GalleryFilter::ColoredPencil);
    e.set("strokePressure", 15.0);
    let mut paper = e.clone();
    paper.set("strokePressure", 0.0);
    for value in [-1e20, -1e3, 1e3, 1e20] {
        s.fill_rect(B, &[value, value, value, 1.0]);
        assert!(draw(&s, &e, 96) == draw(&s, &paper, 96), "flat {value} picked up ink");
    }
}
