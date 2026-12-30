//! Snap Neutral Midtones (#28044): per-channel gammas from near-neutral midtones in the image,
//! verified against the measured 340x120 reference document, monochromatic invariance, edge cases
//! and cancellation.

use super::{Error, Kind, analyze, analyze_with_snap, snap_neutral_midtones, snap_neutral_midtones_rgba};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 340, y1: 120 };

/// The two halves of the measured document: 17 colour strips, and 17 gray ones with one brown among them.
fn strips() -> [Vec<[i32; 3]>; 2] {
    let top = (0..17).map(|i| [60 + 6 * i, 50 + 5 * i, 30 + 4 * i]).collect();
    let bottom = (0..17).map(|i| if i == 8 { [130, 110, 100] } else { [70 + 5 * i; 3] }).collect();
    [top, bottom]
}

fn image(sample: SampleType, halves: &[Vec<[i32; 3]>; 2]) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
    for (half, colours) in halves.iter().enumerate() {
        for (i, c) in colours.iter().enumerate() {
            let (x, y) = (i as i32 * 20, half as i32 * 60);
            let [r, g, b] = c.map(|v| v as f32 / 255.0);
            s.fill_rect(Rect::new(x, y, x + 20, y + 60), &[r, g, b, 1.0]);
        }
    }
    s
}

fn apply_rows(c: [i32; 3], rows: &[[f32; 3]; 3], depth: SampleType) -> [i32; 3] {
    std::array::from_fn(|i| {
        let [black, white, gamma] = rows[i];
        let t = ((c[i] as f32 / 255.0 - black) / (white - black)).clamp(0.0, 1.0);
        let value = if depth == SampleType::F32 { t.powf(1.0 / gamma) } else { super::super::levels_gamma(t, gamma) };
        (value * 255.0).round() as i32
    })
}

fn assert_valid_rows(rows: &[[f32; 3]; 3]) {
    for [black, white, gamma] in rows {
        assert!(black.is_finite() && white.is_finite() && gamma.is_finite(), "{rows:?}");
        assert!(*black >= 0.0 && *white <= 1.0 && *black < *white, "{rows:?}");
        assert!((0.1..=9.99).contains(gamma), "gamma out of range: {rows:?}");
    }
}

#[test]
fn per_channel_with_snap_matches_measured_document_within_three_levels() {
    let halves = strips();
    let measured: [(usize, usize, [i32; 3]); 10] = [
        (0, 0, [0, 0, 0]),
        (0, 4, [86, 52, 19]),
        (0, 8, [148, 103, 47]),
        (0, 12, [203, 154, 79]),
        (0, 16, [255, 204, 114]),
        (1, 0, [44, 52, 62]),
        (1, 4, [102, 103, 105]),
        (1, 8, [199, 154, 128]),
        (1, 12, [199, 204, 202]),
        (1, 16, [242, 255, 255]),
    ];
    for sample in SampleType::ALL {
        let s = image(sample, &halves);
        let rows = analyze_with_snap(&s, AREA, Kind::Tone, true, &Interrupt::NONE).unwrap();
        assert_valid_rows(&rows);
        assert!(rows[0][2] > 1.0 && rows[2][2] < 1.0, "expected red gamma > 1 and blue gamma < 1: {rows:?}");
        for (half, i, want) in measured {
            let got = apply_rows(halves[half][i], &rows, sample);
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 3), "{sample:?}, half {half}, strip {i}: got {got:?}, want {want:?}");
        }
    }
}

#[test]
fn dark_light_with_snap_matches_measured_document_within_three_levels() {
    let halves = strips();
    let measured: [(usize, usize, [i32; 3]); 10] = [
        (0, 0, [0, 0, 0]),
        (0, 4, [78, 50, 21]),
        (0, 8, [141, 98, 47]),
        (0, 12, [199, 145, 78]),
        (0, 16, [255, 193, 110]),
        (1, 0, [37, 50, 62]),
        (1, 4, [95, 98, 102]),
        (1, 8, [195, 145, 122]),
        (1, 12, [195, 193, 188]),
        (1, 16, [241, 238, 233]),
    ];
    for sample in SampleType::ALL {
        let s = image(sample, &halves);
        let rows = analyze_with_snap(&s, AREA, Kind::DarkLight, true, &Interrupt::NONE).unwrap();
        assert_valid_rows(&rows);
        for (half, i, want) in measured {
            let got = apply_rows(halves[half][i], &rows, sample);
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 3), "{sample:?}, half {half}, strip {i}: got {got:?}, want {want:?}");
        }
    }
}

#[test]
fn monochromatic_contrast_is_unchanged_by_snap() {
    let s = image(SampleType::U8, &strips());
    let without = analyze_with_snap(&s, AREA, Kind::Contrast, false, &Interrupt::NONE).unwrap();
    let with = analyze_with_snap(&s, AREA, Kind::Contrast, true, &Interrupt::NONE).unwrap();
    assert_eq!(with, without);
    for row in with {
        assert_eq!(row[2], 1.0);
    }
}

#[test]
fn snap_off_matches_existing_analyze_for_every_kind() {
    let s = image(SampleType::U8, &strips());
    for kind in [Kind::Tone, Kind::Contrast, Kind::Color, Kind::DarkLight] {
        assert_eq!(analyze_with_snap(&s, AREA, kind, false, &Interrupt::NONE).unwrap(), analyze(&s, AREA, kind, &Interrupt::NONE).unwrap(), "{kind:?}");
    }
    // Auto Color keeps its own median neutralization even if snap is passed.
    assert_eq!(analyze_with_snap(&s, AREA, Kind::Color, true, &Interrupt::NONE).unwrap(), analyze(&s, AREA, Kind::Color, &Interrupt::NONE).unwrap());
}

#[test]
fn gammas_follow_the_image_rather_than_fixed_constants() {
    let base = analyze_with_snap(&image(SampleType::U8, &strips()), AREA, Kind::Tone, true, &Interrupt::NONE).unwrap();
    // Uniform brightness shift (+40) leaves the gammas invariant.
    let shifted = strips().map(|half| half.into_iter().map(|c| c.map(|v| v + 40)).collect());
    let after_shift = analyze_with_snap(&image(SampleType::U8, &shifted), AREA, Kind::Tone, true, &Interrupt::NONE).unwrap();
    for (a, b) in base.iter().zip(after_shift) {
        assert!((a[2] - b[2]).abs() < 0.01, "shift changed gamma: {base:?} vs {after_shift:?}");
    }
    // Reversing strip order leaves the gammas identical.
    let reversed = strips().map(|half| half.into_iter().rev().collect());
    let after_rev = analyze_with_snap(&image(SampleType::U8, &reversed), AREA, Kind::Tone, true, &Interrupt::NONE).unwrap();
    assert_eq!(after_rev, base);

    // Swapping red and blue channels swaps the red and blue gammas.
    let swapped = strips().map(|half| half.into_iter().map(|[r, g, b]| [b, g, r]).collect());
    let after_swap = analyze_with_snap(&image(SampleType::U8, &swapped), AREA, Kind::Tone, true, &Interrupt::NONE).unwrap();
    assert!((after_swap[0][2] - base[2][2]).abs() < 1e-4 && (after_swap[2][2] - base[0][2]).abs() < 1e-4, "channel swap: {base:?} vs {after_swap:?}");
}

#[test]
fn one_colour_empty_saturated_and_cancelled_layers_are_safe() {
    let area = Rect::new(0, 0, 8, 8);
    for colour in [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [0.5, 0.5, 0.5], [0.51, 0.5, 0.49], [1.0, 0.0, 0.0]] {
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(area, &[colour[0], colour[1], colour[2], 1.0]);
        for kind in [Kind::Tone, Kind::Contrast, Kind::DarkLight] {
            let rows = analyze_with_snap(&s, area, kind, true, &Interrupt::NONE).unwrap();
            assert_valid_rows(&rows);
        }
    }
    let empty = Surface::new(PixelFormat::RGBA8);
    for kind in [Kind::Tone, Kind::Contrast, Kind::DarkLight] {
        assert_eq!(analyze_with_snap(&empty, area, kind, true, &Interrupt::NONE).unwrap(), [[0.0, 1.0, 1.0]; 3]);
        assert_eq!(analyze_with_snap(&empty, Rect::new(0, 0, 0, 0), kind, true, &Interrupt::NONE).unwrap(), [[0.0, 1.0, 1.0]; 3]);
    }
    // Pure saturated pixels (no near-neutral midtones) keep gamma 1.0.
    let mut sat = Surface::new(PixelFormat::RGBA8);
    sat.fill_rect(Rect::new(0, 0, 4, 8), &[0.9, 0.1, 0.1, 1.0]);
    sat.fill_rect(Rect::new(4, 0, 8, 8), &[0.1, 0.1, 0.9, 1.0]);
    let sat_rows = analyze_with_snap(&sat, area, Kind::Tone, true, &Interrupt::NONE).unwrap();
    assert_eq!(sat_rows.map(|r| r[2]), [1.0; 3]);

    // Degenerate ends and non-finite/transparent RGBA inputs stay finite.
    assert_eq!(snap_neutral_midtones(&sat, area, [(0.5, 0.5); 3], &Interrupt::NONE).unwrap(), [1.0; 3]);
    assert_eq!(
        snap_neutral_midtones_rgba(&[[f32::NAN, 0.5, 0.5, 1.0], [0.5, 0.5, 0.5, 0.0], [0.5, f32::INFINITY, 0.5, 1.0]], [(0.0, 1.0); 3], SampleType::U8),
        [1.0; 3]
    );

    // Cancellation returns Err(Error::Cancelled).
    let s = image(SampleType::U8, &strips());
    assert_eq!(analyze_with_snap(&s, AREA, Kind::Tone, true, &Interrupt::cancel_only(&|| true)), Err(Error::Cancelled));
    assert_eq!(analyze_with_snap(&s, AREA, Kind::DarkLight, true, &Interrupt::cancel_only(&|| true)), Err(Error::Cancelled));
}

#[test]
fn rgba_slice_helper_matches_surface_snap_gammas() {
    let halves = strips();
    let s = image(SampleType::U8, &halves);
    let rows = analyze_with_snap(&s, AREA, Kind::Tone, true, &Interrupt::NONE).unwrap();
    let ends = rows.map(|r| (r[0], r[1]));
    let pixels: Vec<[f32; 4]> = halves.iter().flatten().map(|c| [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, 1.0]).collect();
    let from_slice = snap_neutral_midtones_rgba(&pixels, ends, SampleType::U8);
    for (a, b) in rows.iter().map(|r| r[2]).zip(from_slice) {
        assert!((a - b).abs() < 1e-4, "surface {a} vs slice {b}");
    }
}
