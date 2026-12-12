//! Background Eraser with the hotspot on a semi-transparent pixel (#18092): the sample carries the
//! hotspot's alpha, and a pixel much more opaque than the sample is kept. Expected values are the
//! reference application's measurements from the issue (8-bit RGB, 60 px hard round tip, one click,
//! Sampling Continuous, Tolerance 50 unless stated).

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba};

use crate::bg_erase::{BgEraseSettings, apply_background_eraser};
use crate::replace::{Limits, Sampling};
use crate::{BrushSettings, Stroke, StrokePoint};

const RED: [i32; 3] = [255, 0, 0];

/// Allowed deviation from the measured values.
const LEVELS: i32 = 2;

/// The click lands in the middle of a 20 px patch; the surroundings are read inside the tip, outside
/// the patch.
const CLICK: (i32, i32) = (100, 100);
const AROUND: (i32, i32) = (100, 120);

fn rgba(c: [i32; 3], alpha: i32) -> [f32; 4] {
    [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, alpha as f32 / 255.0]
}

fn settings(tolerance_percent: f32, sampling: Sampling, limits: Limits) -> BgEraseSettings {
    BgEraseSettings { sampling, limits, tolerance: tolerance_percent / 100.0, ..Default::default() }
}

/// One click on a patch of `patch` (straight RGBA) inside a field of `around`; the surface after it.
fn click(fmt: PixelFormat, around: [f32; 4], patch: [f32; 4], bs: &BgEraseSettings) -> Surface {
    let mut s = Surface::new(fmt);
    s.fill_rect(Rect::new(0, 0, 200, 200), &from_rgba(&fmt, around));
    s.fill_rect(Rect::new(CLICK.0 - 10, CLICK.1 - 10, CLICK.0 + 10, CLICK.1 + 10), &from_rgba(&fmt, patch));
    let stroke = Stroke {
        brush: BrushSettings { size: 60.0, hardness: 1.0, spacing: 0.25, pressure_size: false, ..Default::default() },
        points: vec![StrokePoint::new(CLICK.0 as f64, CLICK.1 as f64, 1.0)],
    };
    apply_background_eraser(&mut s, &stroke, bs, None).unwrap();
    s
}

fn levels(s: &Surface, at: (i32, i32)) -> [i32; 4] {
    s.rgba(at.0, at.1).map(|v| (v * 255.0).round() as i32)
}

fn assert_near(got: i32, want: i32, what: &str) {
    assert!((got - want).abs() <= LEVELS, "{what}: got {got}, measured {want}");
}

#[test]
fn opaque_pixels_around_a_semi_transparent_hotspot_are_kept_by_how_opaque_they_are() {
    let rows = [(128, 0), (102, 94), (64, 253), (26, 255), (5, 255), (3, 255)];
    for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16] {
        for sampling in [Sampling::Continuous, Sampling::Once] {
            for limits in [Limits::Discontiguous, Limits::Contiguous] {
                let bs = settings(50.0, sampling, limits);
                for (hotspot, want) in rows {
                    let s = click(fmt, rgba(RED, 255), rgba(RED, hotspot), &bs);
                    let what = format!("{fmt:?} {sampling:?} {limits:?}, hotspot alpha {hotspot}");
                    assert_near(levels(&s, AROUND)[3], want, &what);
                    assert_eq!(levels(&s, CLICK)[3], 0, "{what}: the hotspot patch itself is erased");
                }
            }
        }
    }
}

#[test]
fn a_higher_tolerance_erases_more_of_the_opaque_pixels() {
    let bs = settings(100.0, Sampling::Continuous, Limits::Discontiguous);
    for (hotspot, want) in [(26, 201), (64, 123)] {
        let s = click(PixelFormat::RGBA8, rgba(RED, 255), rgba(RED, hotspot), &bs);
        assert_near(levels(&s, AROUND)[3], want, &format!("Tolerance 100, hotspot alpha {hotspot}"));
    }
}

#[test]
fn semi_transparent_pixels_compare_their_own_alpha_with_the_hotspot() {
    let bs = settings(50.0, Sampling::Continuous, Limits::Discontiguous);
    for (pixels, hotspot, want) in [(128, 26, 73), (64, 26, 3), (64, 3, 27), (64, 5, 25), (26, 3, 3)] {
        let s = click(PixelFormat::RGBA8, rgba(RED, pixels), rgba(RED, hotspot), &bs);
        assert_near(levels(&s, AROUND)[3], want, &format!("pixels at {pixels} around a hotspot at {hotspot}"));
    }
}

#[test]
fn a_hotspot_more_opaque_than_the_pixels_erases_them() {
    let bs = settings(50.0, Sampling::Continuous, Limits::Discontiguous);
    for (pixels, hotspot) in [(26, 255), (128, 255), (26, 128)] {
        let s = click(PixelFormat::RGBA8, rgba(RED, pixels), rgba(RED, hotspot), &bs);
        assert_eq!(levels(&s, AROUND)[3], 0, "pixels at {pixels} around a hotspot at {hotspot}");
    }
}

#[test]
fn colour_and_alpha_distances_combine_by_the_larger_one() {
    let patch = [200, 40, 40];
    let around = rgba([200, 60, 40], 255);
    for (tolerance, hotspot, want) in [(50.0, 102, [200, 94, 40, 94]), (100.0, 102, [200, 156, 40, 44]), (50.0, 64, [200, 60, 40, 253])] {
        let bs = settings(tolerance, Sampling::Continuous, Limits::Discontiguous);
        let got = levels(&click(PixelFormat::RGBA8, around, rgba(patch, hotspot), &bs), AROUND);
        let what = format!("Tolerance {tolerance}, hotspot alpha {hotspot}");
        for (g, w) in got.into_iter().zip(want) {
            assert_near(g, w, &what);
        }
    }
}

#[test]
fn a_transparent_hotspot_still_erases_nothing() {
    let bs = settings(50.0, Sampling::Continuous, Limits::Discontiguous);
    let s = click(PixelFormat::RGBA8, rgba(RED, 64), rgba(RED, 0), &bs);
    assert_eq!(levels(&s, AROUND)[3], 64);
}

#[test]
fn protect_foreground_and_32_bit_keep_the_colour_only_match() {
    let around = rgba(RED, 255);
    let blue = [0.0, 0.0, 1.0, 1.0];
    let cases = [
        (PixelFormat::RGBA8, BgEraseSettings { protect_foreground: true, foreground: blue, ..settings(50.0, Sampling::Continuous, Limits::Discontiguous) }),
        (PixelFormat::RGBA32F, settings(50.0, Sampling::Continuous, Limits::Discontiguous)),
    ];
    for (fmt, bs) in cases {
        let semi = click(fmt, around, rgba(RED, 26), &bs);
        let opaque = click(fmt, around, rgba(RED, 255), &bs);
        assert_eq!(levels(&semi, AROUND), levels(&opaque, AROUND), "{fmt:?}, protect {}", bs.protect_foreground);
    }
}
