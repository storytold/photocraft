//! Watercolor pools pigment at colour boundaries and protects highlights (#28519).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 128, 64);

fn draw(s: &Surface, detail: f32, shadows: f32, texture: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::Watercolor);
    e.set("brushDetail", detail);
    e.set("shadowIntensity", shadows);
    e.set("texture", texture);
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, B, B, None, tile, Some(B)).read_region(B)
}

#[test]
fn pigment_collects_in_a_wider_rim_at_low_detail_or_high_texture() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(B, &[0.8, 0.2, 0.2, 1.0]);
    s.fill_rect(Rect::new(64, 0, 128, 64), &[0.2, 0.8, 0.2, 0.5]);
    let input = s.read_region(B);
    let rim = |detail, texture| {
        let out = draw(&s, detail, 1.0, texture, 128);
        for (i, p) in out.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(p[3], input[i * 4 + 3]);
            if !(48..80).contains(&(i % 128)) {
                assert_eq!(p, &input[i * 4..i * 4 + 4]);
            }
        }
        let row = &out.as_chunks::<4>().0[32 * 128..33 * 128];
        row.iter().filter(|p| p[..3].iter().all(|v| *v < 0.3)).count()
    };
    let (broad, normal, thin, textured) = (rim(1., 1.), rim(9., 1.), rim(14., 1.), rim(9., 3.));
    assert!(broad > normal && normal > thin && thin > 0 && textured > normal, "{broad} {normal} {thin} {textured}");
    assert_eq!(thin, 1);
}

#[test]
fn transparent_pixels_do_not_stain_the_wash_or_rim() {
    for hidden in [[0.0; 4], [0.2, 0.8, 0.2, 0.0]] {
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(B, &hidden);
        s.fill_rect(Rect::new(18, 12, 45, 50), &[0.8, 0.2, 0.2, 1.0]);
        s.fill_rect(Rect::new(69, 23, 70, 24), &[0.8, 0.2, 0.2, 1.0]);
        let input = s.read_region(B);
        let pixels = input.as_chunks::<4>().0;
        for (detail, texture) in [(1.0, 3.0), (14.0, 1.0)] {
            for tile in [128, 23] {
                let out = draw(&s, detail, 1.0, texture, tile);
                for (i, (source, pixel)) in pixels.iter().zip(out.as_chunks::<4>().0).enumerate() {
                    assert_eq!(pixel[3], source[3]);
                    if source[3] > 0.0 {
                        assert_eq!(pixel, source, "pixel {i}, detail {detail}, texture {texture}, tile {tile}");
                    }
                }
            }
        }
    }
}

#[test]
fn finest_rim_follows_the_lighter_side_on_both_axes() {
    let white = [1.0; 4];
    let red = [0.8, 0.2, 0.2, 1.0];
    let black = [0.0, 0.0, 0.0, 1.0];
    for (half, before, after, edge_len) in
        [(Rect::new(64, 0, 128, 64), 32 * 128 + 63, 32 * 128 + 64, 64), (Rect::new(0, 32, 128, 64), 31 * 128 + 64, 32 * 128 + 64, 128)]
    {
        for dark in [red, black] {
            for (first, second, light_edge) in [(white, dark, before), (dark, white, after)] {
                let mut s = Surface::new(PixelFormat::RGBA8);
                s.fill_rect(B, &first);
                s.fill_rect(half, &second);
                let input = s.read_region(B);
                let out = draw(&s, 14.0, 1.0, 1.0, 128);
                if dark == red {
                    assert!(out[light_edge * 4 + 1] < input[light_edge * 4 + 1]);
                }
                let changed = input.as_chunks::<4>().0.iter().zip(out.as_chunks::<4>().0).filter(|(a, b)| a != b).count();
                assert_eq!(changed, if dark == red { edge_len } else { 0 });
                assert!(out == draw(&s, 14.0, 1.0, 1.0, 32));
            }
        }
    }
}

#[test]
fn shadows_preserve_colours_with_a_full_strength_channel() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    for (x, rgb) in [[0.5; 3], [0.8, 0.2, 0.2], [1.0, 0.5, 0.0], [1.0; 3]].iter().enumerate() {
        let left = x as i32 * 32;
        s.fill_rect(Rect::new(left, 0, left + 32, 64), &[rgb[0], rgb[1], rgb[2], 1.0]);
    }
    let input = s.read_region(B);
    let strong = draw(&s, 9., 10., 1., 128);
    for x in [16, 48] {
        assert_eq!(&strong[x * 4..x * 4 + 3], &[0.; 3]);
    }
    for x in [80, 112] {
        assert_eq!(&strong[x * 4..x * 4 + 3], &input[x * 4..x * 4 + 3]);
    }
    assert!(draw(&s, 9., 0., 1., 128) == draw(&s, 9., 1., 1., 128));
}

#[test]
fn low_detail_keeps_an_eight_pixel_checker_crisp_across_tiles() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for y in 0..8 {
        for x in 0..16 {
            if (x + y) % 2 == 1 {
                s.fill_rect(Rect::new(x * 8, y * 8, x * 8 + 8, y * 8 + 8), &[1.0]);
            }
        }
    }
    let out = draw(&s, 1., 1., 1., 128);
    let mean = out.iter().sum::<f32>() / out.len() as f32;
    let sd = (out.iter().map(|p| (p - mean).powi(2)).sum::<f32>() / out.len() as f32).sqrt();
    // The white cell starting at (16, 8) loses its corner but keeps the middle of its top edge.
    assert!(out[8 * 128 + 16] < 0.1 && out[8 * 128 + 20] > 0.9);
    assert!(sd > 0.46, "{mean} {sd}");
    assert!(out == draw(&s, 1., 1., 1., 23));
}
