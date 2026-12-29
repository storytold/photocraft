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
