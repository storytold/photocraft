//! Brush tips that wear down while they paint (#28360).

use crate::{BrushSettings, Dab, ErodibleShape, ErodibleTip, Smoothing, Stroke, StrokePoint, TipShape, dabs};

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
