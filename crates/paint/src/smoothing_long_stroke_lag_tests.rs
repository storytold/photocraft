//! Long timed strokes and stationary catch-up measured for #17732.

use photocraft_color::PixelFormat;
use photocraft_raster::Surface;

use super::{DabGenerator, Smoother, StrokePoint, smooth_points, smoothing_pull};
use crate::brush::{BrushSettings, Smoothing};
use crate::render_stroke;

/// The measured stroke: mouse moves 6 px and `step_ms` apart (the reference application read them
/// as a mouse, see `MOUSE_SAMPLE_MS`), then the pointer held still for `hold_ms`.
fn straight(step_ms: f64, hold_ms: f64) -> Vec<StrokePoint> {
    let point = |x: f64| StrokePoint { time: (x - 100.0) * step_ms / 6.0, ..StrokePoint::without_pressure(x, 300.0) };
    let mut points: Vec<_> = (0..=83).map(|i| point(100.0 + f64::from(i) * 6.0)).collect();
    let last = point(600.0);
    points.push(last);
    let mut elapsed = 0.0;
    while elapsed < hold_ms {
        elapsed = (elapsed + 16.0_f64).min(hold_ms);
        points.push(StrokePoint { time: last.time + elapsed, ..last });
    }
    points
}

fn lag(points: &[StrokePoint], amount: f32, catch_up: bool) -> f64 {
    let cfg = Smoothing { amount, catch_up, catch_up_on_end: false, ..Default::default() };
    600.0 - smooth_points(&cfg, 1.0, points).last().expect("the stroke starts at its first point").x
}

#[test]
fn live_preview_skips_spent_points_and_bounds_input_scratch() {
    let points = straight(8.0, 0.0);
    for (enabled, amount) in [(false, 0.0), (true, 0.0), (true, 0.5)] {
        let smoothing = Smoothing { enabled, amount, catch_up_on_end: true, ..Default::default() };
        let mut brush = BrushSettings { size: 16.0, smoothing, ..Default::default() };
        brush.dual_brush.enabled = true;
        let run = |batch| {
            let mut generator = DabGenerator::new(&brush, 1.0);
            let (mut primary, mut dual) = (Vec::new(), Vec::new());
            for chunk in points.chunks(batch) {
                generator.push(chunk, &mut primary, &mut dual);
            }
            let mut preview = generator.clone();
            assert_eq!(preview.scratch.capacity(), 0, "the preview needs no consumed samples");
            assert_eq!(preview.curve_buf.capacity(), 0, "the preview needs no consumed curve input");
            preview.finish(&mut primary, &mut dual);
            assert!(!primary.is_empty() && !dual.is_empty());
            (primary, dual, generator.scratch.capacity())
        };
        assert_eq!(run(points.len()), run(1), "same dabs and scratch space with smoothing ({enabled}, {amount})");
    }
}

#[test]
fn long_timed_strokes_cover_the_measured_lag_by_speed_and_amount() {
    // Distance behind the unsmoothed endpoint, so the tip radius cancels when comparing the rendered edges.
    let cases = [
        (0.10, 8.0, 42.0),
        (0.10, 30.0, 25.0),
        (0.10, 60.0, 7.0),
        (0.25, 8.0, 77.0),
        (0.50, 8.0, 169.0),
        (0.50, 30.0, 95.0),
        (0.50, 60.0, 51.0),
        (0.75, 8.0, 213.0),
        (1.0, 8.0, 213.0),
        (1.0, 30.0, 121.0),
        (1.0, 60.0, 60.0),
    ];
    for (amount, step_ms, expected) in cases {
        let points = straight(step_ms, 0.0);
        assert_eq!(lag(&points, 0.0, false), 0.0);
        // As measured: Stroke Catch-Up on (its default), so a 60 ms gap takes a catch-up step too.
        let actual = lag(&points, amount, true);
        // Within 25 %, or 4 px for the shortest lags: the reference's own 0 % edge varied over 8 px.
        assert!((actual - expected).abs() <= (expected * 0.25).max(4.0), "{:.0}% at {step_ms} ms: {actual} px short, measured {expected}", amount * 100.0);
    }
    let fast = straight(8.0, 0.0);
    assert!((lag(&fast, 0.75, false) - lag(&fast, 1.0, false)).abs() < 20.0);
}

#[test]
fn a_long_timed_stroke_eases_in_place_only_with_catch_up_enabled() {
    let early = straight(8.0, 300.0);
    let late = straight(8.0, 2000.0);
    assert!(lag(&early, 0.50, true) > 60.0);
    assert!(lag(&late, 0.50, true) < 20.0);
    assert_eq!(lag(&late, 0.50, false), lag(&straight(8.0, 0.0), 0.50, false));
}

#[test]
fn the_rendered_dabs_keep_the_start_and_end_with_the_measured_lag() {
    let bounds = |amount, points: &[StrokePoint]| {
        let brush = BrushSettings {
            size: 35.0,
            hardness: 0.0,
            // As measured: Stroke Catch-Up on (its default), Catch-up on Stroke End off.
            smoothing: Smoothing { amount, catch_up: true, catch_up_on_end: false, ..Default::default() },
            ..BrushSettings::default()
        };
        let mut surface = Surface::new(PixelFormat::RGBA8);
        render_stroke(&mut surface, &brush, points, None, false, 1.0);
        surface.content_bounds()
    };
    for (step_ms, band) in [(8.0, 150..=175), (30.0, 70..=110), (60.0, 38..=64)] {
        let points = straight(step_ms, 0.0);
        let unsmoothed = bounds(0.0, &points);
        let smoothed = bounds(0.5, &points);
        assert_eq!(smoothed.x0, unsmoothed.x0, "smoothing leaves the stroke start in place");
        let trailing = unsmoothed.x1 - smoothed.x1;
        assert!(band.contains(&trailing), "a {step_ms} ms stroke trails by {trailing} px");
    }
}

#[test]
fn a_same_time_report_moves_the_target_not_the_brush() {
    // Two reports in one millisecond are one sample: the second moves nothing, and the next
    // timed report takes a single step, towards the newest position.
    let cfg = Smoothing { amount: 0.5, catch_up: true, catch_up_on_end: false, ..Default::default() };
    let points = straight(16.0, 0.0);
    let last = *points.last().expect("the timed straight run has an endpoint");
    let mut smoother = Smoother::new(&cfg, 1.0);
    let mut painted = Vec::new();
    for &point in &points {
        smoother.push(point, &mut painted);
    }
    let (before, count) = (painted.last().expect("the straight run painted").x, painted.len());
    let same_time = StrokePoint { x: last.x + 30.0, ..last };
    smoother.push(same_time, &mut painted);
    assert_eq!(painted.len(), count, "no time passed");
    let next = StrokePoint { x: same_time.x + 6.0, time: last.time + 16.0, ..same_time };
    smoother.push(next, &mut painted);
    assert_eq!(painted.len(), count + 1, "the next timed report paints one step");
    let pull = (painted[count].x - before) / (same_time.x - before);
    assert!((pull - smoothing_pull(0.5)).abs() < 1e-9, "towards the same-time position: {pull}");
}

#[test]
fn a_wobbly_stroke_is_damped_as_measured() {
    // #17732: a wave y = A sin(2 pi x / P) from x 100 to 600, mouse moves every 4 px and 8 ms,
    // Catch-up on Stroke End on; peak-to-peak of the painted centre line over x 200-500.
    let cases = [(30.0, 100.0, [(0.10, 37.7), (0.25, 21.5), (0.50, 9.0), (1.0, 8.1)]), (15.0, 40.0, [(0.10, 9.6), (0.50, 3.1), (1.0, 1.7), (1.0, 1.7)])];
    for (amplitude, period, measured) in cases {
        let points: Vec<_> = (0..=125)
            .map(|i| {
                let x = 100.0 + f64::from(i) * 4.0;
                let y = 300.0 + amplitude * (std::f64::consts::TAU * x / period).sin();
                StrokePoint { time: f64::from(i) * 8.0, ..StrokePoint::without_pressure(x, y) }
            })
            .collect();
        for (amount, want) in measured {
            let cfg = Smoothing { amount, catch_up_on_end: true, ..Default::default() };
            let ys: Vec<f64> = smooth_points(&cfg, 1.0, &points).iter().filter(|p| (200.0..=500.0).contains(&p.x)).map(|p| p.y).collect();
            let got = ys.iter().copied().fold(f64::MIN, f64::max) - ys.iter().copied().fold(f64::MAX, f64::min);
            assert!((got - want).abs() <= want * 0.35 + 1.0, "A {amplitude}, P {period} at {amount}: {got:.1} px, measured {want}");
        }
    }
}
