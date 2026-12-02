//! #17765: a light-pressure computed Pencil retains an opaque minimum footprint.

use photocraft_color::PixelFormat;
use photocraft_raster::Surface;

use crate::dynamics::{StepInput, base_diameter};
use crate::tile::GrayTile;
use crate::{BrushSettings, Control, Dynamic, StrokePoint, TipShape, render_stroke};

fn pencil(size: f32, preset_control: bool) -> BrushSettings {
    let mut b = BrushSettings { size, aliased: true, pressure_size: !preset_control, ..BrushSettings::default() };
    if preset_control {
        b.shape_dynamics.enabled = true;
        b.shape_dynamics.size = Dynamic { control: Control::PenPressure, ..Dynamic::default() };
    }
    b
}

fn width(b: &BrushSettings, pressure: f32, format: PixelFormat) -> usize {
    let mut surface = Surface::new(format);
    let points = [StrokePoint::new(100.0, 100.0, pressure), StrokePoint::new(300.0, 100.0, pressure)];
    render_stroke(&mut surface, b, &points, None, false, 1.0);
    let mut width = 0;
    for y in 0..200 {
        let alpha = surface.rgba(200, y)[3];
        assert!(alpha == 0.0 || alpha == 1.0, "Pencil ink must stay opaque: {alpha}");
        width += usize::from(alpha > 0.0);
    }
    width
}

fn diameter(b: &BrushSettings, pressure: f32) -> f32 {
    base_diameter(b, &StepInput { point: StrokePoint::new(100.0, 100.0, pressure), direction: 0.0, initial_direction: 0.0, step: 0 })
}

#[test]
fn option_and_preset_pressure_keep_the_measured_low_pressure_widths() {
    for preset in [false, true] {
        for format in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
            // Issue measurements allow one pixel at these large nominal sizes.
            for (size, pressure, expected) in [(41.0, 0.01, 3usize), (41.0, 0.05, 4), (41.0, 0.1, 5), (101.0, 0.01, 3), (101.0, 0.02, 4)] {
                let actual = width(&pencil(size, preset), pressure, format);
                assert!(actual.abs_diff(expected) <= 1, "size={size}, pressure={pressure}, preset={preset}, {format:?}: {actual}, expected {expected} ±1");
            }
        }
    }
}

#[test]
fn small_pencils_keep_two_pixels_or_one_pixel_exactly() {
    for preset in [false, true] {
        for format in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
            for pressure in [0.01, 0.1, 0.3, 0.5] {
                assert_eq!(width(&pencil(3.0, preset), pressure, format), 2, "pressure={pressure}, preset={preset}");
            }
            for pressure in [0.0, 0.01, 0.3, 0.5, 1.0] {
                assert_eq!(width(&pencil(1.0, preset), pressure, format), 1);
            }
        }
    }
}

#[test]
fn half_and_full_pressure_keep_the_previous_diameter_and_raster() {
    for preset in [false, true] {
        for size in [41.0, 101.0] {
            for pressure in [0.5, 1.0] {
                let b = pencil(size, preset);
                assert_eq!(diameter(&b, pressure), size * pressure);
                let baseline = BrushSettings { size: size * pressure, pressure_size: false, ..pencil(size, false) };
                assert_eq!(width(&b, pressure, PixelFormat::RGBA8), width(&baseline, 1.0, PixelFormat::RGBA8));
            }
        }
    }
}

#[test]
fn soft_antialiased_sampled_and_block_tips_retain_their_pressure_scaling() {
    let b = pencil(41.0, false);
    for brush in [
        BrushSettings { hardness: 0.5, ..b.clone() },
        BrushSettings { aliased: false, ..b.clone() },
        BrushSettings { square: true, ..b.clone() },
        BrushSettings { tip: TipShape::Sampled(GrayTile::from_f32(1, 1, &[1.0])).into(), ..b.clone() },
    ] {
        assert_eq!(diameter(&brush, 0.01), 41.0 * 0.01);
    }
}

#[test]
fn nonpressure_size_controls_and_minimum_keep_their_existing_meaning() {
    let mut b = pencil(41.0, true);
    // An active nonpressure preset takes precedence over the pressure-size option.
    b.pressure_size = true;
    b.shape_dynamics.size = Dynamic { control: Control::Fade, fade_steps: 1, ..Dynamic::default() };
    assert_eq!(base_diameter(&b, &StepInput { point: StrokePoint::default(), direction: 0.0, initial_direction: 0.0, step: 1 }), 0.0);
    b.shape_dynamics.size = Dynamic { control: Control::PenPressure, minimum: 0.5, ..Dynamic::default() };
    assert_eq!(diameter(&b, 0.01), 41.0 * (0.5 + 0.5 * 0.01));
}
