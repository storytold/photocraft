//! Brush tips that wear down while they paint (#28360).

use crate::{BrushSettings, Dab, ErodibleShape, ErodibleTip, Smoothing, Stroke, StrokePoint, TipShape, dabs, worn_tip};

fn paint(shape: ErodibleShape, softness: f32, points: Vec<StrokePoint>) -> Vec<Dab> {
    let brush = BrushSettings {
        size: 60.0,
        spacing: 0.02,
        pressure_size: false,
        pressure_opacity: false,
        tip: TipShape::Erodible(ErodibleTip { shape, softness, ..Default::default() }).into(),
        smoothing: Smoothing { enabled: false, ..Default::default() },
        ..Default::default()
    };
    dabs(&Stroke { brush, points })
}

/// How much wider a 640 px mouse stroke ends than it starts.
fn widening(shape: ErodibleShape, softness: f32) -> f32 {
    let out = paint(shape, softness, vec![StrokePoint::without_pressure(0.0, 0.0), StrokePoint::without_pressure(640.0, 0.0)]);
    2.0 * (out[out.len() - 1].radius - out[0].radius)
}

fn pen(pressure: f32, tilt_x: f32, rotation: f32) -> StrokePoint {
    StrokePoint { tilt_x, rotation, ..StrokePoint::new(100.0, 100.0, pressure) }
}

#[test]
fn a_point_widens_along_the_stroke_faster_when_softer_and_a_prism_does_not() {
    let [hard, half, soft] = [0.0, 0.52, 1.0].map(|s| widening(ErodibleShape::Point, s));
    assert_eq!(hard, 0.0);
    assert!(half > 1.0 && soft > half, "{half} {soft}");
    assert_eq!(widening(ErodibleShape::Square, 1.0), 0.0);
}

#[test]
fn pressure_tilt_and_rotation_shape_the_print() {
    let click = |shape, p| paint(shape, 0.0, vec![p])[0];
    let (point, square) = (ErodibleShape::Point, ErodibleShape::Square);
    assert!(click(point, pen(1.0, 0.0, 0.0)).radius > click(point, pen(0.1, 0.0, 0.0)).radius);
    let upright = click(square, pen(1.0, 0.0, 0.0));
    assert_eq!(upright.radius, click(square, pen(0.1, 0.0, 0.0)).radius);
    let tilted = click(square, pen(1.0, 60.0, 0.0));
    assert!(tilted.proj_scale < 0.5 * upright.proj_scale, "narrower along the tilt: {}", tilted.proj_scale);
    assert!(tilted.center.x > upright.center.x + 30.0 && tilted.center.y == upright.center.y, "moved along the tilt: {:?}", tilted.center);
    assert!(click(point, pen(1.0, 60.0, 0.0)).radius > click(point, pen(1.0, 0.0, 0.0)).radius, "a tilted cone paints with its side");
    let turned = click(square, pen(1.0, 0.0, 45.0));
    assert!(((turned.angle - upright.angle).abs().to_degrees() - 45.0).abs() < 0.1, "{}", turned.angle);
}

/// The tip wears by the way the brush goes: also back and forth between two dabs, and not while a slack string holds it.
#[test]
fn a_tip_wears_by_the_way_of_the_brush() {
    let brush = |smoothing| BrushSettings {
        size: 60.0,
        spacing: 1.0,
        tip: TipShape::Erodible(ErodibleTip { softness: 1.0, ..Default::default() }).into(),
        smoothing,
        ..Default::default()
    };
    let wear = |smoothing, xs: &[f64]| {
        let points = xs.iter().map(|x| StrokePoint::without_pressure(*x, 0.0)).collect();
        worn_tip(&Stroke { brush: brush(smoothing), points }, 1.0).unwrap().wear
    };
    let off = Smoothing { enabled: false, ..Default::default() };
    let there = wear(off.clone(), &[0.0, 60.0]);
    assert!(there > 0.0 && (wear(off, &[0.0, 30.0, 0.0]) - there).abs() < 1e-4);
    let string = Smoothing { enabled: true, amount: 1.0, pulled_string: true, ..Default::default() };
    assert_eq!(wear(string, &[0.0, 10.0]), 0.0);
}

/// Build-up lays dabs in time along a segment that spacing already walked: the way is worn once, not once per dab.
#[test]
fn build_up_does_not_wear_the_tip_more_than_the_way_goes() {
    let wear = |build_up: bool| {
        let brush = BrushSettings {
            size: 80.0,
            spacing: 0.125,
            build_up,
            build_up_rate: 10.0,
            tip: TipShape::Erodible(ErodibleTip { softness: 1.0, ..Default::default() }).into(),
            smoothing: Smoothing { enabled: false, ..Default::default() },
            ..Default::default()
        };
        let points =
            vec![StrokePoint { time: 0.0, ..StrokePoint::without_pressure(0.0, 0.0) }, StrokePoint { time: 200.0, ..StrokePoint::without_pressure(80.0, 0.0) }];
        worn_tip(&Stroke { brush, points }, 1.0).unwrap().wear
    };
    let plain = wear(false);
    assert!(plain > 0.0);
    assert!((wear(true) - plain).abs() < 1e-4, "{} against {plain}", wear(true));
}

/// The dabs of one segment see the tip as worn at their own place on it, whatever order they were laid in.
#[test]
fn build_up_dabs_on_a_segment_are_as_wide_as_the_spaced_ones_at_the_same_place() {
    let brush = BrushSettings {
        size: 80.0,
        spacing: 0.125,
        build_up: true,
        build_up_rate: 10.0,
        tip: TipShape::Erodible(ErodibleTip { softness: 1.0, ..Default::default() }).into(),
        smoothing: Smoothing { enabled: false, ..Default::default() },
        ..Default::default()
    };
    let points =
        vec![StrokePoint { time: 0.0, ..StrokePoint::without_pressure(0.0, 0.0) }, StrokePoint { time: 200.0, ..StrokePoint::without_pressure(80.0, 0.0) }];
    let out = dabs(&Stroke { brush, points });
    let at = |x: f64| out.iter().filter(|d| (d.center.x - x).abs() < 1e-6).map(|d| d.radius).collect::<Vec<_>>();
    let end = at(80.0);
    assert!(end.len() > 1, "a spaced dab and a timed one end the segment: {end:?}");
    assert!(end.iter().all(|r| (r - end[0]).abs() < 1e-4), "{end:?}");
}
