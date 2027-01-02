//! Charcoal on flat paper, steps, thin stripes and an 8 px checker (#28781).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 96, 96);

fn charcoal(s: &Surface, thickness: f32, detail: f32, balance: f32, invert: bool, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::Charcoal);
    e.set("charcoalThickness", thickness);
    e.set("detail", detail);
    e.set("lightDarkBalance", balance);
    if invert {
        std::mem::swap(&mut e.foreground, &mut e.background);
    }
    let params = FilterParams::FilterGallery { effects: vec![e] };
    apply_tiled(s, &params, B, B, None, tile, Some(B)).read_region(B)
}

#[test]
fn flat_tones_and_an_even_ramp_are_clean_paper_at_any_balance() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for x in 0..96 {
        s.fill_rect(Rect::new(x, 0, x + 1, 96), &[((x - 16) as f32 / 64.0).clamp(0.0, 1.0)]);
    }
    for thickness in [1.0, 4.0, 7.0] {
        for balance in [0.0, 50.0, 100.0] {
            assert!(charcoal(&s, thickness, 5.0, balance, false, 96).iter().all(|&v| v == 1.0), "Thickness {thickness}");
        }
    }
}

#[test]
fn a_colour_stored_under_transparency_draws_no_outline() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.fill_rect(B, &[0.0, 0.0, 0.0, 1.0]);
    s.fill_rect(Rect::new(48, 0, 96, 96), &[1.0, 1.0, 1.0, 0.0]);
    for thickness in [1.0, 7.0] {
        let out = charcoal(&s, thickness, 5.0, 50.0, false, 96);
        assert!(out == charcoal(&s, thickness, 5.0, 50.0, false, 17));
        for (i, p) in out.as_chunks::<4>().0.iter().enumerate() {
            if i % 96 < 48 {
                assert_eq!(p[0], 1.0, "ink beside hidden pixels at {} with Thickness {thickness}", i % 96);
            }
        }
    }
}

#[test]
fn a_thick_outline_is_as_wide_on_a_diagonal_edge_and_round_around_a_dot() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for y in 0..96 {
        s.fill_rect(Rect::new(96 - y, y, 96, y + 1), &[1.0]);
    }
    let out = charcoal(&s, 7.0, 5.0, 50.0, false, 96);
    assert!(out == charcoal(&s, 7.0, 5.0, 50.0, false, 17));
    for y in 0..96 {
        for x in 0..96 {
            // Ten pixels from the edge is inside the outline; thirteen is outside it.
            match x + y {
                82 => assert!(out[y * 96 + x] < 1.0, "outline missing at ({x}, {y})"),
                76 => assert_eq!(out[y * 96 + x], 1.0, "ink beyond the outline at ({x}, {y})"),
                _ => {}
            }
        }
    }
    s.fill_rect(B, &[0.0]);
    s.fill_rect(Rect::new(48, 48, 50, 50), &[1.0]);
    let out = charcoal(&s, 7.0, 5.0, 50.0, false, 17);
    assert!(out[41 * 96 + 41] < 1.0 && out[41 * 96 + 56] < 1.0, "the halo has a gap off the row and column");
}

#[test]
fn fine_detail_at_the_image_border_is_found_like_inside_it() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for y in 0..12 {
        for x in 0..12 {
            if (x + y) % 2 == 1 {
                s.fill_rect(Rect::new(8 * x, 8 * y, 8 * x + 8, 8 * y + 8), &[1.0]);
            }
        }
    }
    let out = charcoal(&s, 1.0, 5.0, 50.0, false, 96);
    assert!(out == charcoal(&s, 1.0, 5.0, 50.0, false, 17));
    let corner = (0..8).flat_map(|y| (0..8).map(move |x| y * 96 + x)).filter(|&i| out[i] < 1.0);
    assert!(corner.count() > 0, "no strokes in the corner cell");
    for line in [Rect::new(0, 0, 1, 96), Rect::new(95, 0, 96, 96), Rect::new(0, 0, 96, 1), Rect::new(0, 95, 96, 96)] {
        s.fill_rect(B, &[0.0]);
        s.fill_rect(line, &[1.0]);
        let out = charcoal(&s, 1.0, 5.0, 50.0, false, 96);
        assert!(out == charcoal(&s, 1.0, 5.0, 50.0, false, 17));
        let ink = (0..96 * 96).filter(|&i| line.contains((i % 96) as i32, (i / 96) as i32) && out[i] < 1.0);
        assert!(ink.count() > 0, "a border line at {line:?} has no strokes");
    }
}

#[test]
fn a_gradient_that_runs_into_the_border_stays_paper() {
    // Across, down, diagonal, and curved so that it is steeper at one border than the other.
    let ramps: [fn(f32, f32) -> f32; 4] = [|x, _| x / 95.0, |_, y| y / 95.0, |x, y| (x + y) / 190.0, |x, y| (x * x + y * y) / 18050.0];
    for (n, ramp) in ramps.into_iter().enumerate() {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
        for y in 0..96 {
            for x in 0..96 {
                s.fill_rect(Rect::new(x, y, x + 1, y + 1), &[ramp(x as f32, y as f32)]);
            }
        }
        let out = charcoal(&s, 1.0, 5.0, 50.0, false, 96);
        assert!(out == charcoal(&s, 1.0, 5.0, 50.0, false, 17));
        let inked = out.iter().position(|&v| v < 1.0).map(|i| (i % 96, i / 96));
        assert_eq!(inked, None, "ramp {n} has ink");
    }
}

#[test]
fn a_hard_step_near_the_border_stays_paper() {
    // A step 10 px from a border, on either side and either way round, on both axes.
    for (line, dark) in [
        (Rect::new(10, 0, 96, 96), true),
        (Rect::new(0, 0, 86, 96), true),
        (Rect::new(0, 10, 96, 96), true),
        (Rect::new(0, 0, 96, 86), true),
        (Rect::new(10, 0, 96, 96), false),
        (Rect::new(0, 86, 96, 96), false),
    ] {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
        s.fill_rect(B, &[if dark { 0.0 } else { 1.0 }]);
        s.fill_rect(line, &[if dark { 1.0 } else { 0.0 }]);
        let out = charcoal(&s, 1.0, 5.0, 50.0, false, 96);
        assert!(out == charcoal(&s, 1.0, 5.0, 50.0, false, 17));
        let inked = out.iter().position(|&v| v < 1.0).map(|i| (i % 96, i / 96));
        assert_eq!(inked, None, "step {line:?} (dark first: {dark}) has ink");
    }
}

#[test]
fn infinite_and_nan_channels_leave_finite_pixels() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    s.fill_rect(B, &[0.5; 3]);
    for (i, v) in
        [[f32::INFINITY, 0.5, 0.5], [f32::NEG_INFINITY, 0.5, 0.5], [f32::INFINITY, f32::NEG_INFINITY, 0.5], [f32::NAN, 0.5, 0.5]].into_iter().enumerate()
    {
        let x = 10 + 20 * i as i32;
        s.fill_rect(Rect::new(x, 40, x + 2, 42), &v);
    }
    for thickness in [1.0, 7.0] {
        let out = charcoal(&s, thickness, 5.0, 50.0, false, 17);
        assert!(out.iter().all(|v| v.is_finite()), "Thickness {thickness}");
    }
}

#[test]
fn a_thick_outline_is_on_the_dark_side_and_ignores_hue_and_alpha() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    s.fill_rect(B, &[0.0, 0.0, 0.0, 0.5]);
    s.fill_rect(Rect::new(48, 0, 96, 96), &[1.0; 4]);
    assert!(charcoal(&s, 1.0, 5.0, 50.0, false, 96).as_chunks::<4>().0.iter().all(|p| p[0] == 1.0));
    let out = charcoal(&s, 7.0, 5.0, 50.0, false, 96);
    assert!(out == charcoal(&s, 7.0, 5.0, 50.0, false, 17));
    let src = s.read_region(B);
    for (i, (a, b)) in src.as_chunks::<4>().0.iter().zip(out.as_chunks::<4>().0).enumerate() {
        assert_eq!(a[3], b[3]);
        let x = i % 96;
        if (40..48).contains(&x) {
            assert!(b[0] < 0.1, "outline missing at {x}");
        } else if !(32..48).contains(&x) {
            assert_eq!(b[0], 1.0, "ink outside outline at {x}");
        }
    }
    s.fill_rect(B, &[0.8, 0.2, 0.2, 1.0]);
    s.fill_rect(Rect::new(48, 0, 96, 96), &[0.2, 0.8, 0.2, 1.0]);
    assert!(charcoal(&s, 7.0, 5.0, 50.0, false, 96).iter().all(|&v| v == 1.0));
}

#[test]
fn thick_outlines_touch_narrow_bright_stripes() {
    for stripe in [Rect::new(50, 0, 53, 96), Rect::new(0, 50, 96, 53)] {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
        s.fill_rect(stripe, &[1.0]);
        for (thickness, radius) in [(2.0, 3), (7.0, 11)] {
            let out = charcoal(&s, thickness, 5.0, 50.0, false, 96);
            assert_eq!(out, charcoal(&s, thickness, 5.0, 50.0, false, 17));
            for (i, &v) in out.iter().enumerate() {
                let coord = if stripe.width() == 3 { i % 96 } else { i / 96 };
                if (50 - radius..50).contains(&coord) || (53..53 + radius).contains(&coord) {
                    assert!(v < 1.0, "outline missing at {coord} with Thickness {thickness}");
                } else if !(50..53).contains(&coord) {
                    assert_eq!(v, 1.0, "ink beyond the outline at {coord} with Thickness {thickness}");
                }
            }
        }
    }
}

#[test]
fn permuted_float_channels_of_equal_average_leave_paper_clear() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    for (a, b) in [([1.0 / 255.0, 127.0 / 255.0, 1.0], [1.0, 127.0 / 255.0, 1.0 / 255.0]), ([f32::MAX, 0.5, -f32::MAX], [f32::MAX, -f32::MAX, 0.5])] {
        s.fill_rect(B, &a);
        s.fill_rect(Rect::new(48, 0, 96, 96), &b);
        assert!(charcoal(&s, 7.0, 5.0, 50.0, false, 17).iter().all(|&v| v == 1.0));
    }
}

#[test]
fn flat_finite_hdr_tones_leave_paper_clear() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    for v in [-2.0e38, 2.0e38] {
        s.fill_rect(B, &[v; 3]);
        assert!(charcoal(&s, 7.0, 5.0, 50.0, false, 17).iter().all(|&v| v == 1.0));
    }
}

#[test]
fn fine_detail_draws_separate_rising_strokes_with_adjustable_coverage_and_weight() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for y in 0..12 {
        for x in 0..12 {
            if (x + y) % 2 == 1 {
                s.fill_rect(Rect::new(8 * x, 8 * y, 8 * x + 8, 8 * y + 8), &[1.0]);
            }
        }
    }
    let out = charcoal(&s, 1.0, 5.0, 50.0, false, 96);
    let inverse = charcoal(&s, 1.0, 5.0, 50.0, true, 17);
    assert!(out.iter().zip(inverse).all(|(a, b)| (a + b - 1.0).abs() < 0.0001));
    let count = |v: &[f32]| v.iter().filter(|&&c| c < 1.0).count();
    let ink = |v: &[f32]| v.iter().map(|x| 1.0 - x).sum::<f32>();
    assert!(count(&out) > out.len() / 12 && count(&out) < out.len() / 3);
    assert!(count(&charcoal(&s, 1.0, 0.0, 50.0, false, 96)) < count(&out));
    assert!(ink(&charcoal(&s, 1.0, 5.0, 0.0, false, 96)) < ink(&out));
    assert!(ink(&charcoal(&s, 1.0, 5.0, 100.0, false, 96)) > ink(&out));
    let mut along = 0.0;
    let mut across = 0.0;
    for y in 8..88 {
        for x in 8..88 {
            let i = y * 96 + x;
            along += (out[i] - out[i + 95]).abs();
            across += (out[i] - out[i + 97]).abs();
        }
    }
    assert!(along < across * 0.5, "along {along}, across {across}");
}
