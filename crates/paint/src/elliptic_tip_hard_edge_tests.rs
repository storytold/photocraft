//! #18101: a hard computed ellipse keeps a one-pixel edge along its long and short axes.

use super::*;
use crate::bg_erase::{BgEraseSettings, apply_background_eraser};
use crate::replace::Sampling;
use crate::{Stroke, StrokePoint, dabs};

fn brush(angle: f32, roundness: f32, hardness: f32) -> BrushSettings {
    BrushSettings {
        size: 40.0,
        angle,
        roundness,
        hardness,
        pressure_size: false,
        pressure_opacity: false,
        smoothing: crate::Smoothing { enabled: false, ..Default::default() },
        ..Default::default()
    }
}

fn stroke(brush: BrushSettings) -> Stroke {
    Stroke { brush, points: vec![StrokePoint::new(200.0, 40.0, 1.0)] }
}

fn coverage(angle: f32, roundness: f32, hardness: f32) -> (Rect, Vec<f32>) {
    let stroke = stroke(brush(angle, roundness, hardness));
    let dab = dabs(&stroke)[0];
    let context = BrushContext::new(&stroke.brush);
    let rect = context.dab_rect(&dab, false);
    let mut pixels = Vec::new();
    context.rasterize(&dab, false, rect, &mut pixels);
    (rect, pixels)
}

fn alpha(coverage: f32) -> i32 {
    ((1.0 - coverage) * 255.0).round() as i32
}

fn erased_size(rect: Rect, coverage: &[f32]) -> (i32, i32, usize) {
    let (mut x0, mut y0, mut x1, mut y1, mut count) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN, 0);
    for (i, value) in coverage.iter().enumerate() {
        if alpha(*value) < 10 {
            let (x, y) = (rect.x0 + (i % rect.width() as usize) as i32, rect.y0 + (i / rect.width() as usize) as i32);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
            count += 1;
        }
    }
    assert!(count > 0);
    (x1 - x0, y1 - y0, count)
}

#[test]
fn nonfinite_hard_ellipse_angles_leave_the_requested_raster_empty() {
    let context = BrushContext::new(&brush(0.0, 0.3, 1.0));
    let mut dab = Dab::round(photocraft_geom::Point::new(200.0, 40.0), 20.0, 1.0);
    dab.roundness = 0.3;
    // Keep a finite, nonempty raster request so malformed angle bounds cannot hide the bug.
    let rect = context.dab_rect(&dab, false);
    assert!(!rect.is_empty());
    for angle in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        dab.angle = angle;
        let mut pixels = vec![0.75; 19];
        context.rasterize(&dab, false, rect, &mut pixels);
        assert_eq!(pixels.len(), rect.width() as usize * rect.height() as usize);
        assert!(pixels.iter().all(|&v| v == 0.0), "non-finite angle {angle} must not paint the raster rectangle");
        super::reference::compare(&context, &dab, false, rect, false);
    }
}

#[test]
fn the_finite_zero_gradient_ellipse_center_remains_fully_covered() {
    assert_eq!(hard_ellipse_coverage(0.0, 0.0, (0.3, 1.0), 0.5, 0.0), 1.0);
}

#[test]
fn hard_ellipse_erased_bounds_match_the_measured_sizes_within_one_pixel() {
    // Reference measurements (size, erased pixels); -30° is measured too, though not a Done-when line.
    for (angle, expected, measured) in [(0.0, (39, 11), 345usize), (45.0, (29, 29), 355), (90.0, (11, 39), 345), (-30.0, (33, 21), 349)] {
        let (rect, pixels) = coverage(angle, 0.3, 1.0);
        let (width, height, count) = erased_size(rect, &pixels);
        assert!((width - expected.0).abs() <= 1 && (height - expected.1).abs() <= 1, "{angle}°: {width}×{height}, {count} erased pixels");
        // The old tip erased 264–272 pixels; one pixel of edge all round is roughly 30 pixels.
        assert!(count.abs_diff(measured) <= 30, "{angle}°: {count} erased pixels, reference {measured}");
    }
}

#[test]
fn rotated_ellipse_at_minus_thirty_degrees_lowers_the_right_end() {
    let (rect, pixels) = coverage(-30.0, 0.3, 1.0);
    let at = |x: i32, y: i32| alpha(pixels[((y - rect.y0) as usize * rect.width() as usize) + (x - rect.x0) as usize]);
    // Reference: click at (400,40), (412,46) erased and (412,33) untouched; here the click is at (200,40).
    assert!(at(212, 46) < 10, "(212,46) is erased");
    assert_eq!(at(212, 33), 255, "(212,33) is untouched");
}

#[test]
fn round_hard_tip_keeps_its_width_and_soft_shoulder() {
    // Today's round 40 px hard tip: 38 px erased across, a 3 px partly erased ramp (254 222 75).
    let (rect, pixels) = coverage(0.0, 1.0, 1.0);
    let (width, height, _) = erased_size(rect, &pixels);
    assert!((width - 38).abs() <= 1 && (height - 38).abs() <= 1, "round tip {width}×{height}");
    let row: Vec<i32> = (200..rect.x1).map(|x| alpha(pixels[((40 - rect.y0) as usize * rect.width() as usize) + (x - rect.x0) as usize])).collect();
    let partial = row.iter().filter(|&&a| (10..=249).contains(&a)).count();
    assert!(partial >= 2, "the round tip keeps its wider ramp, not the ellipse's 1 px edge: {row:?}");
}

#[test]
fn hard_ellipse_has_at_most_one_partial_pixel_per_principal_axis_edge() {
    let (rect, pixels) = coverage(0.0, 0.3, 1.0);
    let at = |x: i32, y: i32| alpha(pixels[((y - rect.y0) as usize * rect.width() as usize) + (x - rect.x0) as usize]);
    for values in [
        (rect.x0..200).map(|x| at(x, 40)).collect::<Vec<_>>(),
        (200..rect.x1).map(|x| at(x, 40)).collect(),
        (rect.y0..40).map(|y| at(200, y)).collect(),
        (40..rect.y1).map(|y| at(200, y)).collect(),
    ] {
        assert!(values.iter().filter(|&&a| (10..=249).contains(&a)).count() <= 1, "edge alpha {values:?}");
    }
}

#[test]
fn rotated_ellipse_keeps_the_measured_counter_clockwise_orientation() {
    let (rect, pixels) = coverage(45.0, 0.3, 1.0);
    let at = |x: i32, y: i32| alpha(pixels[((y - rect.y0) as usize * rect.width() as usize) + (x - rect.x0) as usize]);
    for (x, y) in [(210, 30), (188, 50)] {
        assert!(at(x, y) < 10, "({x},{y}) is erased");
    }
    for (x, y) in [(210, 50), (188, 30)] {
        assert_eq!(at(x, y), 255, "({x},{y}) is untouched");
    }
}

#[test]
fn round_soft_sampled_aliased_small_dual_and_projected_tips_keep_the_scalar_oracle() {
    let context = BrushContext::new(&brush(0.0, 1.0, 1.0));
    let mut circle = Dab::round(photocraft_geom::Point::new(200.0, 40.0), 20.0, 1.0);
    let rect = context.dab_rect(&circle, false);
    super::reference::compare(&context, &circle, false, rect, false);
    let mut expected = Vec::new();
    context.rasterize(&circle, false, rect, &mut expected);
    for angle in [45.0f32, 90.0] {
        // The round fast path intentionally ignores rotation. Rotating coordinates in the
        // scalar oracle adds rounding noise, so compare circles to their unrotated baseline.
        circle.angle = angle.to_radians();
        let mut actual = Vec::new();
        context.rasterize(&circle, false, rect, &mut actual);
        assert!(actual.iter().zip(&expected).all(|(a, b)| a.to_bits() == b.to_bits()));
    }
    for (hardness, roundness, radius, aliased, dual, projection) in [
        (0.9999, 0.3, 20.0, false, false, 1.0),
        (0.5, 0.3, 20.0, false, false, 1.0),
        (1.0, 0.3, 20.0, true, false, 1.0),
        (1.0, 0.3, 5.0, false, false, 1.0),
        (1.0, 0.3, 20.0, false, true, 1.0),
        (1.0, 0.3, 20.0, false, false, 0.6),
    ] {
        let mut b = brush(0.0, roundness, hardness);
        b.aliased = aliased;
        let context = BrushContext::new(&b);
        let mut dab = Dab::round(photocraft_geom::Point::new(200.0, 40.0), radius, 1.0);
        dab.roundness = roundness;
        dab.proj_scale = projection;
        for angle in [0.0f32, 45.0, 90.0] {
            dab.angle = angle.to_radians();
            super::reference::compare(&context, &dab, dual, context.dab_rect(&dab, dual), false);
        }
    }
    let mut b = brush(45.0, 0.3, 1.0);
    b.tip = crate::TipShape::Sampled(crate::GrayTile::from_fn(3, 3, |_, _| 1.0)).into();
    let context = BrushContext::new(&b);
    let dab = dabs(&stroke(b))[0];
    super::reference::compare(&context, &dab, false, context.dab_rect(&dab, false), false);
}

#[test]
fn background_eraser_uses_the_hard_ellipse_coverage_at_each_rgba_depth() {
    let background = [0.2, 0.4, 0.6, 1.0];
    for format in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
        let mut surface = Surface::new(format);
        surface.fill_rect(Rect::new(160, 0, 240, 80), &background);
        let settings = BgEraseSettings { sampling: Sampling::BackgroundSwatch, background, ..Default::default() };
        apply_background_eraser(&mut surface, &stroke(brush(0.0, 0.3, 1.0)), &settings, None).unwrap();
        assert!(surface.rgba(181, 40)[3] < 10.0 / 255.0 && surface.rgba(218, 40)[3] < 10.0 / 255.0, "{format:?}: both ends erase fully");
        assert!(surface.rgba(179, 40)[3] > 249.0 / 255.0 && surface.rgba(220, 40)[3] > 249.0 / 255.0, "{format:?}: beyond the edge stays opaque");
    }
}
