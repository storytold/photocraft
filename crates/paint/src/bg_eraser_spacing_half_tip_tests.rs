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
