//! #28482: Pressure for Size replaces the size control, so its Tilt Scale no longer shapes the dab.

use photocraft_color::PixelFormat;
use photocraft_raster::Surface;

use crate::{BrushSettings, Control, Dynamic, ShapeDynamics, StrokePoint, render_stroke};

fn tip(erase: bool, pressure_size: bool) -> BrushSettings {
    BrushSettings {
        size: 41.0,
        hardness: 1.0,
        erase,
        pressure_size,
        shape_dynamics: ShapeDynamics { enabled: true, size: Dynamic::controlled(Control::PenTilt), tilt_scale: 2.0, ..Default::default() },
        ..Default::default()
    }
}

/// The width and height a tap at pressure 0.5 changes by half or more, with the pen leaning by `tilt`.
fn tap(brush: &BrushSettings, tilt: f32) -> (usize, usize) {
    let before = if brush.erase { 1.0 } else { 0.0 };
    let mut target = Surface::with_default(PixelFormat::RGBA8, &[0.0, 0.0, 0.0, before]);
    render_stroke(&mut target, brush, &[StrokePoint { tilt_x: tilt, ..StrokePoint::new(80.5, 80.5, 0.5) }], None, false, 1.0);
    let inked = |x: i32, y: i32| (target.rgba(x, y)[3] - before).abs() >= 0.5;
    ((0..160).filter(|&x| inked(x, 80)).count(), (0..160).filter(|&y| inked(80, y)).count())
}

#[test]
fn pressure_for_size_keeps_the_dab_round_under_a_leaning_pen() {
    for erase in [false, true] {
        let upright = tap(&tip(erase, true), 0.0);
        assert!(upright.0 == upright.1 && upright.0.abs_diff(21) <= 1, "erase {erase}: {upright:?}, the reference 21x21");
        for tilt in [45.0, 75.0] {
            assert_eq!(tap(&tip(erase, true), tilt), upright, "erase {erase}, tilt {tilt}");
        }
        // With the toggle off, Tilt Scale still stretches the height.
        let (width, height) = tap(&tip(erase, false), 45.0);
        assert!(height > width, "erase {erase}, toggle off: {width}x{height}");
    }
    // A flat tip was not measured with the toggle on: it keeps its stretch.
    let flat = BrushSettings { roundness: 0.5, ..tip(false, true) };
    assert!(tap(&flat, 45.0).1 > tap(&flat, 0.0).1);
}
