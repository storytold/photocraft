//! The Background Eraser skips nominal grid points that are too close to the preceding stamp (#18099).

use photocraft_color::PixelFormat;
use photocraft_geom::{Point, Rect};
use photocraft_raster::Surface;

use crate::bg_erase::{BgEraseSettings, apply_background_eraser};
use crate::dynamics::DabGenerator;
use crate::replace::Sampling;
use crate::{BrushSettings, Dab, Stroke, StrokePoint, dabs, dabs_with};

fn brush(size: f32, spacing: f32, roundness: f32, angle: f32) -> BrushSettings {
    let mut brush = BrushSettings { size, spacing, roundness, angle, hardness: 1.0, ..BrushSettings::default() };
    brush.smoothing.amount = 0.0;
    // The stamps follow the input's own corners: Smoothing's corner rounding would bend them (and
    // overshoot a short leg), which these tests about the nominal grid do not measure.
    brush.smoothing.enabled = false;
    brush
}

fn drag(from: Point, to: Point) -> Vec<StrokePoint> {
    (0..=60)
        .map(|step| {
            let t = f64::from(step) / 60.0;
            StrokePoint::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t, 1.0)
        })
        .collect()
}

fn background_dabs(stroke: &Stroke) -> Vec<Dab> {
    dabs_with(stroke, DabGenerator::new(&stroke.brush, 1.0).for_background_eraser())
}

fn assert_pitch(stamps: &[Dab], pitch: f64, span: f64) {
    let steps = (span / pitch).floor() as usize;
    assert_eq!(stamps.len(), steps + 1, "expected {pitch}px pitch across {span}px");
    let first = stamps.first().unwrap().center;
    for (index, dab) in stamps.iter().enumerate() {
        let distance = (dab.center.x - first.x).hypot(dab.center.y - first.y);
        assert!((distance - pitch * index as f64).abs() < 1e-3, "dab {index}: {distance}, pitch {pitch}");
    }
}

#[test]
fn round_tips_stamp_the_first_grid_multiple_at_or_beyond_half_the_tip() {
    let points = drag(Point::new(100.0, 30.0), Point::new(500.0, 30.0));
    for (diameter, spacing, pitch) in [
        (20.0, 0.01, 10.0),
        (20.0, 0.03, 10.2),
        (20.0, 0.25, 10.0),
        (20.0, 0.50, 10.0),
        (20.0, 1.00, 20.0),
        (40.0, 0.10, 20.0),
        (40.0, 0.20, 24.0),
        (40.0, 0.30, 24.0),
        (40.0, 0.35, 28.0),
        (40.0, 0.40, 32.0),
        (40.0, 0.45, 36.0),
        (40.0, 0.60, 24.0),
        (40.0, 0.75, 30.0),
    ] {
        let stroke = Stroke { brush: brush(diameter, spacing, 1.0, 0.0), points: points.clone() };
        assert_pitch(&background_dabs(&stroke), pitch, 400.0);
    }
    let reverse = Stroke { brush: brush(40.0, 0.4, 1.0, 0.0), points: points.iter().copied().rev().collect() };
    assert_pitch(&background_dabs(&reverse), 32.0, 400.0);
}

#[test]
fn elliptic_tips_use_the_extent_in_the_direction_of_the_stroke() {
    let from = Point::new(100.0, 500.0);
    for (end, angle, spacing, expected) in [
        (Point::new(500.0, 500.0), 0.0, 0.4, 24.0),
        (Point::new(100.0, 100.0), 0.0, 0.4, 16.0),
        (Point::new(500.0, 500.0), 0.0, 0.5, 20.0),
        (Point::new(100.0, 100.0), 0.0, 0.5, 10.0),
        (Point::new(100.0, 100.0), 90.0, 0.4, 24.0),
        (Point::new(400.0, 200.0), 0.0, 0.4, 16.0),
        (Point::new(400.0, 200.0), 45.0, 0.4, 24.0),
    ] {
        let span = (end.x - from.x).hypot(end.y - from.y);
        let stroke = Stroke { brush: brush(40.0, spacing, 0.5, angle), points: drag(from, end) };
        assert_pitch(&background_dabs(&stroke), expected, span);
    }
}

#[test]
fn a_dense_nominal_grid_does_not_exhaust_the_background_eraser_stamp_budget() {
    // 250 px at 0.0001 px nominal pitch crosses 2.5 million grid slots and needs only 501 stamps.
    // One segment trips the old per-segment cap; five segments trip the old per-stroke cap.
    for segments in [1, 5] {
        let points = (0..=segments).map(|index| StrokePoint::new(50.0 + 250.0 * f64::from(index) / f64::from(segments), 30.0, 1.0)).collect();
        let stroke = Stroke { brush: brush(1.0, 0.01, 0.01, 0.0), points };
        assert_pitch(&background_dabs(&stroke), 0.5, 250.0);
    }
}

#[test]
fn a_moving_pen_tilt_that_does_not_stretch_the_tip_keeps_the_dense_grid_whole() {
    let mut brush = brush(1.0, 0.01, 0.01, 0.0);
    brush.shape_dynamics.enabled = true;
    brush.shape_dynamics.size.control = crate::Control::PenTilt;
    brush.shape_dynamics.tilt_scale = 0.0;
    let points = vec![StrokePoint::new(50.0, 30.0, 1.0), StrokePoint { tilt_x: 1.0, ..StrokePoint::new(300.0, 30.0, 1.0) }];
    assert_pitch(&background_dabs(&Stroke { brush, points }), 0.5, 250.0);
}

#[test]
fn a_nominal_skip_cannot_run_past_a_turn_toward_the_short_axis() {
    let points = vec![StrokePoint::new(0.0, 0.0, 1.0), StrokePoint::new(1.0, 0.0, 1.0), StrokePoint::new(1.0, 12.0, 1.0)];
    let stroke = Stroke { brush: brush(20.0, 0.03, 0.1, 0.0), points };
    let dabs = background_dabs(&stroke);
    // Pitch is 0.06. The 68th grid slot travels 4.08 px, one along x and the rest along y.
    let first_after_turn = dabs[1].center;
    assert_eq!(first_after_turn.x, 1.0);
    assert!((first_after_turn.y - 3.08).abs() < 1e-5, "{first_after_turn:?}");
}

#[test]
fn varying_pressure_keeps_the_first_eligible_nominal_slot_on_each_side_of_a_turn() {
    let mut tip = brush(20.0, 0.07, 1.0, 0.0);
    tip.pressure_size = true;
    let points = [StrokePoint::new(0.0, 0.0, 0.25), StrokePoint::new(36.0, 0.0, 0.75), StrokePoint::new(36.0, 18.0, 0.35)];
    let stroke = Stroke { brush: tip, points: points.to_vec() };
    let mut expected = vec![Point::new(0.0, 0.0)];
    let mut radius = f64::from(stroke.brush.size * points[0].pressure / 2.0);
    let pitch = |pressure: f32| f64::from((stroke.brush.size * pressure).max(1.0) * stroke.brush.spacing);
    let mut next = pitch(points[0].pressure);
    for [from, to] in [[points[0], points[1]], [points[1], points[2]]] {
        let (dx, dy) = (to.x - from.x, to.y - from.y);
        let length = dx.hypot(dy);
        while next <= length {
            let fraction = next / length;
            let at = Point::new(from.x + fraction * dx, from.y + fraction * dy);
            let pressure = from.pressure + (to.pressure - from.pressure) * fraction as f32;
            let previous = *expected.last().unwrap();
            let distance = (at.x - previous.x).hypot(at.y - previous.y);
            if distance * (1.0_f64 + 4e-6).sqrt() >= radius {
                expected.push(at);
                radius = f64::from(stroke.brush.size * pressure / 2.0);
            }
            next += pitch(pressure);
        }
        next -= length;
    }
    let actual: Vec<_> = background_dabs(&stroke).into_iter().map(|dab| dab.center).collect();
    assert_eq!(actual.len(), expected.len());
    for (dab, at) in actual.into_iter().zip(expected) {
        assert!((dab.x - at.x).hypot(dab.y - at.y) < 1e-8, "{dab:?} vs {at:?}");
    }
}

#[test]
fn a_committed_low_spacing_stroke_has_scallops_while_standard_brush_pitch_is_unchanged() {
    let points = drag(Point::new(100.0, 30.0), Point::new(500.0, 30.0));
    let stroke = Stroke { brush: brush(20.0, 0.25, 1.0, 0.0), points };
    assert_pitch(&dabs(&stroke), 5.0, 400.0);

    let mut surface = Surface::new(PixelFormat::RGBA8);
    surface.fill_rect(Rect::new(0, 0, 540, 60), &[1.0, 1.0, 1.0, 1.0]);
    let settings = BgEraseSettings { sampling: Sampling::Once, ..Default::default() };
    apply_background_eraser(&mut surface, &stroke, &settings, None).unwrap();
    for x in [130, 140, 150] {
        let under_dab = surface.rgba(x, 38)[3];
        let between_dabs = surface.rgba(x + 5, 38)[3];
        assert!(between_dabs - under_dab > 0.15, "the edge must scallop at {x}: {under_dab}, {between_dabs}");
    }
}

#[test]
fn the_live_generator_carries_the_last_stamp_between_pointer_events() {
    let stroke = Stroke { brush: brush(40.0, 0.4, 0.5, 0.0), points: drag(Point::new(100.0, 30.0), Point::new(500.0, 30.0)) };
    let mut live = DabGenerator::new(&stroke.brush, 1.0).for_background_eraser();
    let (mut stamps, mut dual) = (Vec::new(), Vec::new());
    for batch in stroke.points.chunks(3) {
        live.push(batch, &mut stamps, &mut dual);
    }
    live.finish(&mut stamps, &mut dual);
    assert_eq!(stamps, background_dabs(&stroke));
    assert_pitch(&stamps, 24.0, 400.0);
}

/// Each stamp carries the path walked up to it, however the input is cut into points and where it turns.
#[test]
fn stamps_carry_the_path_walked_to_them() {
    let mut points = drag(Point::new(100.0, 30.0), Point::new(300.0, 30.0));
    points.extend(drag(Point::new(300.0, 30.0), Point::new(100.0, 30.0)));
    let stamps = background_dabs(&Stroke { brush: brush(40.0, 0.6, 1.0, 0.0), points });
    let mut there = 0;
    for pair in stamps.windows(2) {
        assert!(pair[1].path > pair[0].path, "{} then {}", pair[0].path, pair[1].path);
    }
    for stamp in &stamps {
        let out = stamp.center.x - 100.0;
        let path = f64::from(stamp.path);
        there += usize::from((path - out).abs() < 0.01);
        assert!((path - out).abs() < 0.01 || (path - (400.0 - out)).abs() < 0.01, "x {} at path {path}", stamp.center.x);
    }
    assert!(there > 1 && there < stamps.len(), "stamps on the way out and on the way back");
}
