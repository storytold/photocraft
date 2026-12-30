//! Patchwork's relief is lit from the top (#28853).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 72;

/// A flat square of `color` with Patchwork at the default size, as RGBA samples.
fn patchwork(color: [f32; 3], relief: f32) -> Vec<f32> {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in 0..SIDE {
        for x in 0..SIDE {
            s.write_pixel(x, y, &[color[0], color[1], color[2], 0.5]);
        }
    }
    let mut e = GalleryEffect::new(GalleryFilter::Patchwork);
    e.set("relief", relief);
    let b = Rect::new(0, 0, SIDE, SIDE);
    let fp = FilterParams::FilterGallery { effects: vec![e] };
    apply_tiled(&s, &fp, b, b, None, 256, Some(b)).read_region(b)
}

fn red(out: &[f32], x: usize, y: usize) -> f32 {
    out[(y * SIDE as usize + x) * 4]
}

/// Spread of the averages of the pixel rows (`rows`) or columns.
fn spread(out: &[f32], rows: bool) -> f32 {
    let n = SIDE as usize;
    let means: Vec<f32> = (0..n).map(|a| (0..n).map(|b| if rows { red(out, b, a) } else { red(out, a, b) }).sum::<f32>() / n as f32).collect();
    means.iter().copied().fold(f32::MIN, f32::max) - means.iter().copied().fold(f32::MAX, f32::min)
}

#[test]
fn relief_is_lit_from_the_top() {
    let out = patchwork([0.5; 3], 8.0);
    assert!(spread(&out, true) > 3.0 * spread(&out, false), "rows {} columns {}", spread(&out, true), spread(&out, false));
    // The squares are 9 px: every horizontal grid line has a dark groove and a bright rim below it.
    for line in (9..SIDE as usize).step_by(9) {
        for x in 0..SIDE as usize {
            let face = red(&out, x, line + 5);
            assert!(red(&out, x, line - 1) < face && red(&out, x, line) < face, "no groove at {x},{line}");
            assert!(red(&out, x, line + 1) > face && red(&out, x, line + 2) > face, "no rim at {x},{line}");
        }
    }
}

#[test]
fn higher_relief_gives_more_contrast() {
    let (low, high) = (patchwork([1.0; 3], 8.0), patchwork([1.0; 3], 25.0));
    assert!(spread(&high, true) > spread(&low, true));
    assert!((0..SIDE as usize).all(|x| red(&high, x, 9) < 0.1), "grooves on white are nearly black");
    // Away from the grid line, Relief 0 leaves every square flat.
    let flat = patchwork([0.5; 3], 0.0);
    for y in (0..SIDE as usize).filter(|y| (1..8).contains(&(y % 9))) {
        for x in (0..SIDE as usize).filter(|x| (1..8).contains(&(x % 9))) {
            let centre = red(&flat, x / 9 * 9 + 4, y / 9 * 9 + 4);
            assert!((red(&flat, x, y) - centre).abs() < 1e-6, "Relief 0 has no shading at {x},{y}");
        }
    }
}

#[test]
fn black_shows_relief_and_colors_keep_their_hue() {
    let rows = |relief: f32| spread(&patchwork([0.0; 3], relief), true);
    let (none, low, high) = (rows(0.0), rows(8.0), rows(25.0));
    assert!(low > 5.0 * none && high > low, "black: {none}, {low}, then {high}");
    let out = patchwork([0.8, 0.2, 0.2], 8.0);
    for p in out.as_chunks::<4>().0 {
        assert!(p[0] > 2.5 * p[1] && (p[1] - p[2]).abs() < 1e-6, "hue changed: {p:?}");
        assert_eq!(p[3], 0.5);
    }
    // A dark saturated color, however dark, gets almost no grey lift, even at the highest Relief.
    for dark in [0.2, 0.1] {
        let out = patchwork([dark, 0.0, 0.0], 25.0);
        assert!(out.as_chunks::<4>().0.iter().any(|p| p[0] > dark));
        for p in out.as_chunks::<4>().0 {
            assert!(p[0] >= 10.0 * p[1] && p[1] == p[2], "saturation lost: {p:?}");
        }
    }
}

#[test]
fn bright_rims_keep_the_hue_of_three_distinct_channels() {
    // The bright rim scales red past 1: all channels must be scaled back together.
    for relief in [8.0, 25.0] {
        let out = patchwork([1.0, 0.5, 0.0], relief);
        for p in out.as_chunks::<4>().0 {
            assert!(p[0] <= 1.0 && p[1] <= 1.0, "out of range: {p:?}");
            assert!((p[1] - 0.5 * p[0]).abs() < 1e-5 && p[2] < 1e-5, "hue changed at relief {relief}: {p:?}");
        }
    }
}

#[test]
fn colors_over_one_are_not_pulled_down_to_one() {
    // A 32-bit float color with red over 1: away from the rims it must not be scaled by red's peak.
    let out = patchwork([2.0, 1.0, 0.5], 8.0);
    for line in (9..SIDE as usize).step_by(9) {
        for x in 0..SIDE as usize {
            let face = (line + 5) * SIDE as usize + x;
            assert!(out[face * 4 + 1] > 0.75 && out[face * 4 + 2] > 0.375, "face darkened at {x},{line}");
        }
    }
}

#[test]
fn huge_float_colors_stay_finite() {
    // A rim must not push a finite channel near the top of the f32 range to infinity and then NaN.
    let out = patchwork([2.5e38, 0.5, 0.0], 25.0);
    assert!(out.iter().all(|v| v.is_finite()), "not finite");
}

#[test]
fn infinite_float_colors_do_not_become_nan() {
    // Grooves scale by exactly 0 at high Relief: an infinite channel must not give inf * 0.
    for color in [[f32::INFINITY, 0.5, 0.0], [f32::NEG_INFINITY, 0.5, 0.0], [f32::NAN, 0.5, 0.0]] {
        let out = patchwork(color, 25.0);
        assert!(out.iter().all(|v| v.is_finite()), "not finite for {color:?}");
    }
}
