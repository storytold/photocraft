//! Odd-distance Motion Blur spreads a pixel over `distance + 1` integer pixels with even strength
//! (`-floor(d/2) ..= +ceil(d/2)`), matching the measured reference at angle 0, angle 90, and wide
//! distances, while keeping even distances symmetric.

use super::*;
use photocraft_color::{ColorMode, PixelFormat, SampleType};

fn fixture_200x120_rgb8() -> (Rect, Surface) {
    let bounds = Rect::new(0, 0, 200, 120);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    s.fill_rect(bounds, &[0.0, 0.0, 0.0]);
    s.write_pixel(60, 60, &[1.0, 1.0, 1.0]);
    s.write_pixel(0, 0, &[1.0, 1.0, 1.0]);
    s.fill_rect(Rect::new(150, 0, 200, 120), &[1.0, 1.0, 1.0]);
    (bounds, s)
}

fn level_u8(surface: &Surface, x: i32, y: i32) -> i32 {
    (surface.sample_channel(x, y, 0) * 255.0).round() as i32
}

fn assert_level_near(actual: i32, expected: i32, context: &str) {
    assert!((actual - expected).abs() <= 1, "{context}: got {actual}, expected {expected} (±1)");
}

#[test]
fn motion_blur_odd_distances_angle_0_match_measured_dot_edge_and_corner() {
    struct Case {
        distance: f32,
        dot_x0: i32,
        dot_x1: i32,
        dot_level: i32,
        edge_levels: &'static [i32],
        corner_levels: &'static [i32],
    }

    let (bounds, source) = fixture_200x120_rgb8();

    let cases = [
        Case { distance: 1.0, dot_x0: 59, dot_x1: 60, dot_level: 128, edge_levels: &[128, 255], corner_levels: &[128] },
        Case { distance: 3.0, dot_x0: 58, dot_x1: 61, dot_level: 64, edge_levels: &[64, 128, 191, 255], corner_levels: &[128, 64] },
        Case { distance: 5.0, dot_x0: 57, dot_x1: 62, dot_level: 42, edge_levels: &[42, 85, 127, 170, 212, 255], corner_levels: &[127, 85, 42] },
        Case {
            distance: 11.0,
            dot_x0: 54,
            dot_x1: 65,
            dot_level: 21,
            edge_levels: &[21, 42, 64, 85, 106, 127, 149, 170, 191, 212, 234, 255],
            corner_levels: &[127, 106, 85, 64, 42, 21],
        },
    ];

    for angle in [0.0_f32, 180.0] {
        for case in &cases {
            let distance = case.distance;
            let params = FilterParams::MotionBlur { angle, distance };
            let out = apply_in(&source, &params, bounds, bounds, None, bounds);

            // Dot at (60, 60): uniform across `distance + 1` pixels, zero immediately outside.
            assert_eq!(level_u8(&out, case.dot_x0 - 1, 60), 0, "angle={angle} d={distance} left of dot");
            for x in case.dot_x0..=case.dot_x1 {
                assert_level_near(level_u8(&out, x, 60), case.dot_level, &format!("angle={angle} d={distance} dot at x={x}"));
            }
            assert_eq!(level_u8(&out, case.dot_x1 + 1, 60), 0, "angle={angle} d={distance} right of dot");

            // Vertical edge at x = 150 (checked at y = 60, away from y = 0 corner).
            let edge_x0 = 150 - (distance as i32 + 1) / 2;
            assert_eq!(level_u8(&out, edge_x0 - 1, 60), 0, "angle={angle} d={distance} left of edge");
            for (i, &expected) in case.edge_levels.iter().enumerate() {
                let x = edge_x0 + i as i32;
                assert_level_near(level_u8(&out, x, 60), expected, &format!("angle={angle} d={distance} edge at x={x}"));
            }

            // Corner pixel at (0, 0) with repeated border pixels.
            for (i, &expected) in case.corner_levels.iter().enumerate() {
                let x = i as i32;
                assert_level_near(level_u8(&out, x, 0), expected, &format!("angle={angle} d={distance} corner at x={x}"));
            }
            assert_eq!(level_u8(&out, case.corner_levels.len() as i32, 0), 0, "angle={angle} d={distance} past corner");
        }
    }
}

#[test]
fn motion_blur_odd_distances_angle_90_puts_extra_pixel_above_dot() {
    let (bounds, source) = fixture_200x120_rgb8();

    for angle in [90.0_f32, -90.0] {
        for (distance, y0, y1, level) in [(1.0_f32, 59, 60, 128), (3.0, 58, 61, 64)] {
            let params = FilterParams::MotionBlur { angle, distance };
            let out = apply_in(&source, &params, bounds, bounds, None, bounds);

            assert_eq!(level_u8(&out, 60, y0 - 1), 0, "angle={angle} d={distance} above dot");
            for y in y0..=y1 {
                assert_level_near(level_u8(&out, 60, y), level, &format!("angle={angle} d={distance} dot at y={y}"));
            }
            assert_eq!(level_u8(&out, 60, y1 + 1), 0, "angle={angle} d={distance} below dot");
            // Horizontal neighbours remain black.
            assert_eq!(level_u8(&out, 59, 60), 0, "angle={angle} d={distance} left of dot");
            assert_eq!(level_u8(&out, 61, 60), 0, "angle={angle} d={distance} right of dot");
        }
    }
}

#[test]
fn motion_blur_even_distances_stay_symmetric_at_angle_0_and_90() {
    let (bounds, source) = fixture_200x120_rgb8();

    for d in [2, 4, 6, 10] {
        let half = d / 2;
        let expected = (255.0_f32 / (d + 1) as f32).round() as i32;

        let out_h = apply_in(&source, &FilterParams::MotionBlur { angle: 0.0, distance: d as f32 }, bounds, bounds, None, bounds);
        assert_eq!(level_u8(&out_h, 60 - half - 1, 60), 0, "angle=0 d={d} left");
        for x in 60 - half..=60 + half {
            assert_level_near(level_u8(&out_h, x, 60), expected, &format!("angle=0 d={d} x={x}"));
        }
        assert_eq!(level_u8(&out_h, 60 + half + 1, 60), 0, "angle=0 d={d} right");

        let out_v = apply_in(&source, &FilterParams::MotionBlur { angle: 90.0, distance: d as f32 }, bounds, bounds, None, bounds);
        assert_eq!(level_u8(&out_v, 60, 60 - half - 1), 0, "angle=90 d={d} above");
        for y in 60 - half..=60 + half {
            assert_level_near(level_u8(&out_v, 60, y), expected, &format!("angle=90 d={d} y={y}"));
        }
        assert_eq!(level_u8(&out_v, 60, 60 + half + 1), 0, "angle=90 d={d} below");
    }
}

#[test]
fn motion_blur_wide_odd_distance_follows_even_integer_spread() {
    let distance = 501.0_f32;
    let expected = 1.0_f32 / 502.0;

    // Horizontal (angle 0): dot at x = 300 spreads uniformly over 49..=550 (502 pixels).
    let bounds_h = Rect::new(0, 0, 600, 16);
    let mut source_h = Surface::new(PixelFormat::RGBA32F);
    source_h.fill_rect(bounds_h, &[0.0, 0.0, 0.0, 1.0]);
    source_h.write_pixel(300, 8, &[1.0, 1.0, 1.0, 1.0]);
    let out_h = apply_in(&source_h, &FilterParams::MotionBlur { angle: 0.0, distance }, bounds_h, bounds_h, None, bounds_h);
    assert!(out_h.sample_channel(48, 8, 0).abs() < 1e-6, "left of wide streak should be 0");
    for x in 49..=550 {
        let got = out_h.sample_channel(x, 8, 0);
        assert!((got - expected).abs() < 1e-5, "wide odd distance angle=0 at x={x}: got {got}, expected {expected}");
    }
    assert!(out_h.sample_channel(551, 8, 0).abs() < 1e-6, "right of wide streak should be 0");

    // Vertical (angle 90): dot at y = 300 spreads uniformly over 49..=550 (extra pixel above).
    let bounds_v = Rect::new(0, 0, 16, 600);
    let mut source_v = Surface::new(PixelFormat::RGBA32F);
    source_v.fill_rect(bounds_v, &[0.0, 0.0, 0.0, 1.0]);
    source_v.write_pixel(8, 300, &[1.0, 1.0, 1.0, 1.0]);
    let out_v = apply_in(&source_v, &FilterParams::MotionBlur { angle: 90.0, distance }, bounds_v, bounds_v, None, bounds_v);
    assert!(out_v.sample_channel(8, 48, 0).abs() < 1e-6, "above wide streak should be 0");
    for y in 49..=550 {
        let got = out_v.sample_channel(8, y, 0);
        assert!((got - expected).abs() < 1e-5, "wide odd distance angle=90 at y={y}: got {got}, expected {expected}");
    }
    assert!(out_v.sample_channel(8, 551, 0).abs() < 1e-6, "below wide streak should be 0");
}

#[test]
fn motion_blur_odd_distance_preserves_depths_transparency_selection_and_borders() {
    let bounds = Rect::new(0, 0, 32, 16);

    // 16-bit and 32-bit float: dot at (16, 8) with distance 3 spreads over x = 14..=17 with 0.25.
    for sample in [SampleType::U16, SampleType::F32] {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
        s.fill_rect(bounds, &[0.0, 0.0, 0.0, 1.0]);
        s.write_pixel(16, 8, &[1.0, 0.5, 0.25, 1.0]);
        let out = apply_in(&s, &FilterParams::MotionBlur { angle: 0.0, distance: 3.0 }, bounds, bounds, None, bounds);
        let tol = if sample == SampleType::U16 { 1.0 / 65_535.0 + 1e-6 } else { 1e-6 };
        assert!(out.sample_channel(13, 8, 0).abs() <= tol, "{sample:?} left");
        for x in 14..=17 {
            assert!((out.sample_channel(x, 8, 0) - 0.25).abs() <= tol, "{sample:?} x={x} R");
            assert!((out.sample_channel(x, 8, 1) - 0.125).abs() <= tol, "{sample:?} x={x} G");
            assert!((out.sample_channel(x, 8, 2) - 0.0625).abs() <= tol, "{sample:?} x={x} B");
        }
        assert!(out.sample_channel(18, 8, 0).abs() <= tol, "{sample:?} right");
    }

    // Transparency: opaque blue dot on transparent red background; no hidden red bleeds in.
    let mut trans = Surface::new(PixelFormat::RGBA32F);
    trans.fill_rect(bounds, &[1.0, 0.0, 0.0, 0.0]);
    trans.write_pixel(16, 8, &[0.0, 0.0, 1.0, 1.0]);
    let blurred = apply(&trans, &FilterParams::MotionBlur { angle: 0.0, distance: 3.0 }, bounds, bounds, None);
    for x in 14..=17 {
        let p = blurred.pixel(x, 8);
        assert!(p[0].abs() < 1e-6 && (p[2] - 1.0).abs() < 1e-6 && (p[3] - 0.25).abs() < 1e-6, "transparent dot x={x}: {p:?}");
    }
    assert!(blurred.pixel(13, 8)[3].abs() < 1e-6 && blurred.pixel(18, 8)[3].abs() < 1e-6);

    // Partial selection (50% coverage) halves the blurred contribution.
    let half = Surface::with_default(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false), &[0.5]);
    let selected = apply(&trans, &FilterParams::MotionBlur { angle: 0.0, distance: 3.0 }, bounds, bounds, Some(&half));
    assert!((selected.pixel(14, 8)[3] - 0.125).abs() < 1e-6, "selection should halve alpha at x=14");
    assert!((selected.pixel(16, 8)[3] - 0.625).abs() < 1e-6, "selection should mix original and blurred alpha at x=16");
}

#[test]
fn motion_blur_fractional_distance_keeps_symmetric_geometry() {
    // Angle 0, distance 2.4 -> steps = 3, symmetric offsets [-1.2, -0.4, 0.4, 1.2].
    // An isolated unit pixel at (16, 8) spreads symmetrically to [0.05, 0.30, 0.30, 0.30, 0.05]
    // across x = 14..=18, with 0 outside.
    let bounds = Rect::new(0, 0, 32, 16);
    let mut source = Surface::new(PixelFormat::RGBA32F);
    source.fill_rect(bounds, &[0.0, 0.0, 0.0, 1.0]);
    source.write_pixel(16, 8, &[1.0, 1.0, 1.0, 1.0]);

    let out = apply_in(&source, &FilterParams::MotionBlur { angle: 0.0, distance: 2.4 }, bounds, bounds, None, bounds);
    let expected = [(13, 0.0_f32), (14, 0.05), (15, 0.30), (16, 0.30), (17, 0.30), (18, 0.05), (19, 0.0)];
    for (x, want) in expected {
        let got = out.sample_channel(x, 8, 0);
        assert!((got - want).abs() < 1e-5, "distance=2.4 at x={x}: got {got}, expected {want}");
    }
}
