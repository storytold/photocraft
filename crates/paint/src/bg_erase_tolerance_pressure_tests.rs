//! #18057: a pen scales Background Eraser tolerance at each dab instead of once per stroke.

use super::{BgEraseSettings, apply_background_eraser};
use crate::replace::{Limits, Sampling, ToleranceControl};
use crate::{BrushSettings, Pose, Stroke, StrokePoint};
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

const BLOCK_WIDTH: i32 = 8;
const MIDDLE: i32 = 72;

/// Eight strips share red and blue. Green moves 20 levels away from the sampled swatch at each strip.
fn color(strip: i32) -> [f32; 4] {
    [200.0 / 255.0, (40 + 20 * strip) as f32 / 255.0, 40.0 / 255.0, 1.0]
}

fn paint(tolerance: f32, tolerance_control: ToleranceControl, size: f32, pressure_size: bool, points: Vec<StrokePoint>) -> Surface {
    paint_posed(tolerance, tolerance_control, size, pressure_size, Pose::default(), points)
}

fn paint_posed(tolerance: f32, tolerance_control: ToleranceControl, size: f32, pressure_size: bool, pose: Pose, points: Vec<StrokePoint>) -> Surface {
    let mut target = Surface::new(PixelFormat::RGBA8);
    for strip in 0..8 {
        target.fill_rect(Rect::new(strip * BLOCK_WIDTH, 0, (strip + 1) * BLOCK_WIDTH, 144), &color(strip));
    }
    let stroke = Stroke { brush: BrushSettings { size, hardness: 1.0, spacing: 0.25, pressure_size, pose, ..Default::default() }, points };
    let settings = BgEraseSettings {
        sampling: Sampling::BackgroundSwatch,
        limits: Limits::Discontiguous,
        tolerance,
        tolerance_control,
        background: color(0),
        ..Default::default()
    };
    apply_background_eraser(&mut target, &stroke, &settings, None).expect("the small stroke fits");
    target
}

fn alpha(surface: &Surface, strip: i32, y: i32) -> u8 {
    (surface.rgba(strip * BLOCK_WIDTH + BLOCK_WIDTH / 2, y)[3] * 255.0).round() as u8
}

fn click(tolerance: f32, control: ToleranceControl, point: StrokePoint) -> [u8; 8] {
    let target = paint(tolerance, control, 101.0, false, vec![point]);
    std::array::from_fn(|strip| alpha(&target, strip as i32, MIDDLE))
}

fn pen(pressure: f32) -> StrokePoint {
    StrokePoint::new(32.0, f64::from(MIDDLE), pressure)
}

fn mouse() -> StrokePoint {
    StrokePoint::without_pressure(32.0, f64::from(MIDDLE))
}

#[test]
fn light_pressure_matches_the_equivalent_mouse_tolerance() {
    for (pressure, first_kept_strip) in [(0.25, 4), (0.50, 7)] {
        let pen = click(1.0, ToleranceControl::PenPressure, pen(pressure));
        let mouse = click(pressure, ToleranceControl::Off, mouse());
        assert_eq!(pen, mouse, "each dab uses its reduced tolerance");
        assert_eq!(pen[0], 0, "the swatch is erased at either pressure");
        assert!(pen[1..first_kept_strip].iter().all(|&alpha| alpha < 255));
        assert!(pen[first_kept_strip..].iter().all(|&alpha| alpha == 255));
    }
}

#[test]
fn mouse_off_and_missing_stylus_wheel_keep_the_whole_tolerance() {
    for tolerance in [0.25, 0.50, 1.0] {
        let full = click(tolerance, ToleranceControl::Off, mouse());
        assert_eq!(click(tolerance, ToleranceControl::PenPressure, mouse()), full);
        assert_eq!(click(tolerance, ToleranceControl::PenPressure, pen(1.0)), full);
        assert_eq!(click(tolerance, ToleranceControl::Off, pen(0.25)), full);
        assert_eq!(click(tolerance, ToleranceControl::StylusWheel, pen(0.25)), full);
    }
}

#[test]
fn tolerance_tracks_the_pressure_ramp_in_both_directions() {
    for increasing in [true, false] {
        let points = (0..=20)
            .map(|step| {
                let pressure = if increasing { 0.1 + step as f32 * 0.045 } else { 1.0 - step as f32 * 0.045 };
                StrokePoint::new(28.0, 24.0 + 4.0 * f64::from(step), pressure)
            })
            .collect();
        let target = paint(1.0, ToleranceControl::PenPressure, 13.0, false, points);
        let (light, heavy) = if increasing { (24, 104) } else { (104, 24) };
        assert_eq!(alpha(&target, 3, light), 255, "the light end keeps the pixel");
        let middle = alpha(&target, 3, 64);
        let heavy = alpha(&target, 3, heavy);
        assert!(heavy < middle && middle < 255, "firmer dabs erase more: {heavy}, {middle}");
    }
}

#[test]
fn pressure_changes_both_tip_size_and_tolerance() {
    let point = StrokePoint::new(28.0, f64::from(MIDDLE), 0.25);
    let both = paint(1.0, ToleranceControl::PenPressure, 101.0, true, vec![point]);
    let size_only = paint(1.0, ToleranceControl::Off, 101.0, true, vec![point]);
    let tolerance_only = paint(1.0, ToleranceControl::PenPressure, 101.0, false, vec![point]);
    assert!(alpha(&both, 3, MIDDLE) < 255, "the centre still erases");
    assert!(alpha(&size_only, 4, MIDDLE) < 255, "the larger tolerance erases a different colour");
    assert_eq!(alpha(&both, 4, MIDDLE), 255, "the lower tolerance keeps it");
    assert!(alpha(&tolerance_only, 3, MIDDLE + 25) < 255, "the full tip reaches the distant pixel");
    assert_eq!(alpha(&both, 3, MIDDLE + 25), 255, "the pressure-sized tip misses it");
}

fn posed_click(pose_pressure: f32, override_pressure: bool, point: StrokePoint) -> [u8; 8] {
    let pose = Pose { enabled: true, pressure: pose_pressure, override_pressure, ..Pose::default() };
    let target = paint_posed(1.0, ToleranceControl::PenPressure, 101.0, false, pose, vec![point]);
    std::array::from_fn(|strip| alpha(&target, strip as i32, MIDDLE))
}

/// The rows measured with Brush Pose on (issue #18057): Tolerance follows the pressure a dab gets after Pose.
#[test]
fn brush_pose_supplies_the_pressure_tolerance_follows() {
    let like = |tolerance: f32| click(tolerance, ToleranceControl::Off, mouse());
    assert_ne!(like(0.25), like(0.5), "the reference tolerances erase differently");
    assert_ne!(like(0.5), like(1.0));
    // Override Pressure on: the pose pressure whatever the pen does.
    assert_eq!(posed_click(0.25, true, pen(1.0)), like(0.25), "pose 25 %, pen 1.0");
    assert_eq!(posed_click(1.0, true, pen(0.25)), like(1.0), "pose 100 %, pen 0.25");
    // Override off: a pen keeps its own pressure, also an explicit 1, while the mouse takes the pose pressure.
    assert_eq!(posed_click(0.25, false, pen(0.5)), like(0.5), "pose 25 %, pen 0.5");
    assert_eq!(posed_click(0.25, false, pen(1.0)), like(1.0), "pose 25 %, pen 1.0");
    assert_eq!(posed_click(0.25, false, mouse()), like(0.25), "pose 25 %, mouse");
    assert_eq!(posed_click(0.5, false, mouse()), like(0.5), "pose 50 %, mouse");
}
