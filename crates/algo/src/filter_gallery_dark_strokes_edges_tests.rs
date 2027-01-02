//! Direction, edge sharpness and Balance in Dark Strokes (#28552).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 96, 96);

fn draw(s: &Surface, balance: f32, black: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::DarkStrokes);
    e.set("balance", balance);
    e.set("blackIntensity", black);
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, B, B, None, tile, Some(B)).read_region(B)
}

fn gray() -> Surface {
    Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false))
}

#[test]
fn the_stroke_cuts_the_upper_left_and_lower_right_corners_only() {
    let mut s = gray();
    s.fill_rect(Rect::new(24, 24, 72, 72), &[1.0]);
    let out = draw(&s, 5.0, 0.0, 96);
    let at = |x: usize, y: usize| out[y * 96 + x];
    assert!(at(26, 26) < 0.1 && at(69, 69) < 0.1);
    assert!(at(26, 69) > 0.9 && at(69, 26) > 0.9);
    assert!(at(29, 29) > 0.9 && at(66, 66) > 0.9);
    let edge = &out[48 * 96 + 12..48 * 96 + 36];
    assert!(edge.iter().filter(|&&v| v > 0.08 && v < 0.92).count() <= 2);
    assert!(out == draw(&s, 5.0, 0.0, 19));
}

#[test]
fn only_high_balance_draws_a_dark_bar_on_a_vertical_colour_boundary() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(B, &[0.8, 0.2, 0.2, 0.5]);
    s.fill_rect(Rect::new(48, 0, 96, 96), &[0.2, 0.8, 0.2, 1.0]);
    let input = s.read_region(B);
    for balance in [0.0, 5.0, 10.0] {
        let out = draw(&s, balance, 6.0, 96);
        assert!(out == draw(&s, balance, 6.0, 17));
        for (p, q) in out.as_chunks::<4>().0.iter().zip(input.as_chunks::<4>().0) {
            assert_eq!(p[3], q[3]);
        }
        let row = out.as_chunks::<4>().0;
        let peak = |x: usize| row[x][0].max(row[x][1]);
        assert!(peak(45) > 0.3 && peak(50) > 0.3);
        for x in 46..50 {
            if balance == 10.0 {
                assert!(peak(x) < 0.1);
            } else {
                assert!(peak(x) > 0.25);
            }
        }
    }
}

#[test]
fn fine_checks_join_in_high_contrast_stripes_up_to_the_right() {
    let mut s = gray();
    for y in 0..12 {
        for x in 0..12 {
            if (x + y) % 2 == 1 {
                s.fill_rect(Rect::new(8 * x, 8 * y, 8 * x + 8, 8 * y + 8), &[1.0]);
            }
        }
    }
    for balance in [5.0, 10.0] {
        let p = draw(&s, balance, 6.0, 96);
        let mut dark = 0;
        let mut light = 0;
        let (mut up, mut down) = (0.0, 0.0);
        for y in 16..80 {
            for x in 16..80 {
                let i = y * 96 + x;
                dark += usize::from(p[i] < 0.08);
                light += usize::from(p[i] > 0.92);
                up += (p[i] - p[i - 95]).abs();
                down += (p[i] - p[i + 97]).abs();
            }
        }
        assert!(dark > 1500 && light > 750 && dark + light > 2800, "{balance}: {dark} dark {light} light");
        assert!(up < down * 0.5, "{balance}: {up} up, {down} down");
    }
}

#[test]
fn a_curved_gradient_has_no_band_where_its_range_passes_the_cutoff() {
    let mut s = gray();
    for x in 0..96 {
        let v = (x as f32 / 95.0).powi(2);
        s.fill_rect(Rect::new(x, 0, x + 1, 96), &[v]);
    }
    let mut plain = GalleryEffect::new(GalleryFilter::DarkStrokes);
    plain.set("whiteIntensity", 0.0);
    plain.set("blackIntensity", 0.0);
    let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![plain] }, B, B, None, 96, Some(B)).read_region(B);
    for y in [20, 48, 70] {
        for x in 12..84 {
            let v = (x as f32 / 95.0).powi(2);
            assert!((out[y * 96 + x] - v).abs() < 0.02, "({x}, {y}): {} for {v}", out[y * 96 + x]);
        }
    }
}

#[test]
fn a_narrow_line_keeps_its_centre() {
    for width in [3, 7, 9, 13] {
        let mut s = gray();
        s.fill_rect(B, &[1.0]);
        s.fill_rect(Rect::new(48, 0, 48 + width, 96), &[0.0]);
        let out = draw(&s, 5.0, 0.0, 96);
        let mid = 48 + width as usize / 2;
        for y in [20, 48, 70] {
            assert!(out[y * 96 + mid] < 0.2, "{width}: {}", out[y * 96 + mid]);
            assert!(out[y * 96 + 30] > 0.9);
        }
    }
}

#[test]
fn a_narrow_line_keeps_its_centre_in_every_direction() {
    for width in [1, 2, 3, 5, 7, 13] {
        // Falling (top left to bottom right), steep and shallow lines, and a horizontal one.
        for name in ["falling", "steep", "shallow", "rising"] {
            let at = |y: i32| match name {
                "falling" => y,
                "steep" => y / 2 + 20,
                "shallow" => 2 * y - 40,
                _ => 100 - y,
            };
            let mut s = gray();
            s.fill_rect(B, &[1.0]);
            for y in 20..76 {
                let x = at(y);
                s.fill_rect(Rect::new(x, y, x + width, y + 1), &[0.0]);
            }
            let out = draw(&s, 5.0, 0.0, 96);
            for y in [30, 48, 60] {
                let x = (at(y) + width / 2) as usize;
                assert!(out[y as usize * 96 + x] < 0.3, "{name} {width}: {}", out[y as usize * 96 + x]);
            }
        }
    }
    let mut s = gray();
    s.fill_rect(B, &[1.0]);
    s.fill_rect(Rect::new(0, 48, 96, 55), &[0.0]);
    assert!(draw(&s, 5.0, 0.0, 96)[51 * 96 + 30] < 0.2);
}

#[test]
fn a_gradual_ramp_gets_no_dark_bar_at_high_balance() {
    let mut s = gray();
    for x in 0..96 {
        let t = ((x as f32 - 40.0) / 16.0).clamp(0.0, 1.0);
        s.fill_rect(Rect::new(x, 0, x + 1, 96), &[t * t * (3.0 - 2.0 * t)]);
    }
    let input = s.read_region(B);
    let out = draw(&s, 10.0, 0.0, 96);
    for x in 38..58 {
        let (v, v0) = (out[48 * 96 + x], input[48 * 96 + x]);
        assert!((v - v0).abs() < 0.05, "{x}: {v} for {v0}");
    }
}

#[test]
fn a_non_finite_sample_does_not_make_bars_depend_on_tiles() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    s.fill_rect(B, &[0.2]);
    s.fill_rect(Rect::new(0, 0, 48, 96), &[0.8]);
    s.fill_rect(Rect::new(49, 10, 50, 11), &[f32::NAN]);
    let whole = draw(&s, 10.0, 6.0, 96);
    let split = draw(&s, 10.0, 6.0, 17);
    for y in 40..90 {
        for x in 44..52 {
            assert_eq!(whole[y * 96 + x], split[y * 96 + x], "({x}, {y})");
        }
    }
    assert!(whole[70 * 96 + 47] < 0.1);
}
