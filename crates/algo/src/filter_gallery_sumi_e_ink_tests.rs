//! Stroke direction and ink placement in Sumi-e (#28592).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 96, 96);

fn ink(s: &Surface, width: f32, pressure: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::SumiE);
    e.set("strokeWidth", width);
    e.set("strokePressure", pressure);
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, B, B, None, tile, Some(B)).read_region(B)
}

fn gray() -> Surface {
    Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false))
}

#[test]
fn width_spreads_the_ink_on_the_darker_side_without_widening_the_underlying_stroke() {
    let mut s = gray();
    s.fill_rect(B, &[1.0]);
    s.fill_rect(Rect::new(16, 16, 80, 80), &[0.5]);
    let bare = ink(&s, 3.0, 0.0, 96);
    assert!(bare == ink(&s, 15.0, 0.0, 96));
    let row = |p: &[f32]| p[48 * 96 + 48..48 * 96 + 96].to_vec();
    let base = row(&bare);
    assert!(base.iter().all(|&v| v > 0.35));
    let reach = |width| {
        let p = row(&ink(&s, width, 2.0, 96));
        assert_eq!(p[0], base[0]);
        assert_eq!(&p[32..], &base[32..]);
        if width == 10.0 {
            assert!(p.contains(&0.0));
        }
        p.iter().zip(&base).filter(|(a, b)| **a + 0.01 < **b).count()
    };
    let (thin, usual, broad) = (reach(3.0), reach(10.0), reach(15.0));
    assert!(thin > 0 && thin < usual && usual < broad, "{thin} {usual} {broad}");
    assert!(ink(&s, 15.0, 2.0, 96) == ink(&s, 15.0, 2.0, 13));
}

#[test]
fn pressure_deepens_only_the_rim_and_ignores_edges_of_equal_peak_brightness() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(B, &[0.8, 0.2, 0.2, 0.5]);
    s.fill_rect(Rect::new(32, 0, 64, 96), &[0.2, 0.8, 0.2, 1.0]);
    s.fill_rect(Rect::new(64, 0, 96, 96), &[1.0, 1.0, 1.0, 1.0]);
    let plain = ink(&s, 10.0, 0.0, 96);
    let usual = ink(&s, 10.0, 2.0, 96);
    let heavy = ink(&s, 10.0, 15.0, 96);
    let input = s.read_region(B);
    for (i, p) in heavy.as_chunks::<4>().0.iter().enumerate() {
        let k = i * 4;
        assert_eq!(p[3], input[k + 3]);
        if i % 96 < 40 {
            assert_eq!(p, &plain[k..k + 4]);
        }
        assert!(p[1] <= usual[k + 1] && usual[k + 1] <= plain[k + 1]);
    }
    assert!(usual.iter().zip(&heavy).any(|(a, b)| *a > *b + 0.1));
}

#[test]
fn even_narrow_strokes_turn_checks_into_stripes_running_up_to_the_right() {
    let mut s = gray();
    for y in 0..12 {
        for x in 0..12 {
            if (x + y) % 2 == 1 {
                s.fill_rect(Rect::new(8 * x, 8 * y, 8 * x + 8, 8 * y + 8), &[1.0]);
            }
        }
    }
    for width in [3.0, 10.0, 15.0] {
        let p = ink(&s, width, 2.0, 96);
        let change = |stride: usize| (16..80).flat_map(|y| (16..80).map(move |x| y * 96 + x)).map(|i| (p[i] - p[i + stride]).abs()).sum::<f32>();
        assert!(change(95) < change(97) * 0.5, "width {width}");
    }
}

#[test]
fn tiles_match_the_whole_layer_across_a_transparent_gap_between_regions() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(B, &[0.0, 0.0, 0.0, 0.0]);
    s.fill_rect(Rect::new(0, 0, 39, 96), &[0.5, 0.5, 0.5, 1.0]);
    s.fill_rect(Rect::new(57, 0, 96, 96), &[1.0, 1.0, 1.0, 1.0]);
    for (width, pressure) in [(3.0, 0.0), (10.0, 2.0), (15.0, 2.0)] {
        assert!(ink(&s, width, pressure, 96) == ink(&s, width, pressure, 13), "width {width} pressure {pressure}");
    }
}

#[test]
fn colour_stored_under_transparency_draws_no_rim() {
    let layer = |hidden: f32| {
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(B, &[hidden, hidden, hidden, 0.0]);
        s.fill_rect(Rect::new(32, 0, 64, 96), &[0.5, 0.5, 0.5, 1.0]);
        s
    };
    let (black, white) = (layer(0.0), layer(1.0));
    for tile in [96, 13] {
        let (a, b) = (ink(&black, 10.0, 15.0, tile), ink(&white, 10.0, 15.0, tile));
        for i in 0..96 * 96 {
            let k = i * 4;
            if i % 96 >= 32 && i % 96 < 64 {
                assert_eq!(a[k..k + 4], b[k..k + 4], "hidden colour shows at pixel {i}");
            }
        }
    }
    // Hidden pixels between colours of equal peak brightness show no dip either.
    let mut gap = Surface::new(PixelFormat::RGBA8);
    gap.fill_rect(B, &[0.0, 0.0, 0.0, 0.0]);
    gap.fill_rect(Rect::new(0, 0, 40, 96), &[1.0, 0.0, 0.0, 1.0]);
    gap.fill_rect(Rect::new(41, 0, 96, 96), &[0.0, 1.0, 0.0, 1.0]);
    let (plain, rimmed) = (ink(&gap, 10.0, 0.0, 96), ink(&gap, 10.0, 15.0, 96));
    for i in (0..96 * 96).filter(|i| i % 96 != 40) {
        assert_eq!(plain[i * 4..i * 4 + 4], rimmed[i * 4..i * 4 + 4], "dip beside the gap at pixel {i}");
    }
    // Opaque grey beside nothing is no contrast edge: Pressure leaves it as it is.
    let (plain, rimmed) = (ink(&white, 10.0, 0.0, 96), ink(&white, 10.0, 15.0, 96));
    for i in (0..96 * 96).filter(|i| (32..64).contains(&(i % 96))) {
        assert_eq!(plain[i * 4..i * 4 + 4], rimmed[i * 4..i * 4 + 4], "rim at pixel {i}");
    }
}
