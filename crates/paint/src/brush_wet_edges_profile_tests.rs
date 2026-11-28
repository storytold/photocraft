//! #17316: own strokes; measured grey levels are acceptance samples, not a copied image.

use photocraft_color::PixelFormat;
use photocraft_raster::Surface;

use crate::{BrushSettings, StrokePoint, render_stroke};

fn paint(size: f32, hardness: f32) -> Surface {
    // Ten-pixel spacing for the60px soft tip reproduces the supplied old column by source
    // calculation. The issue does not explicitly give spacing; keep this fixture choice visible.
    let brush = BrushSettings { size, hardness, spacing: 1.0 / 6.0, wet_edges: true, seed: 17316, ..BrushSettings::default() };
    let mut surface = Surface::new(PixelFormat::RGBA32F);
    render_stroke(
        &mut surface,
        &brush,
        &[StrokePoint::new(100.0, 100.0, 1.0), StrokePoint::new(400.0, 100.0, 1.0)],
        None,
        false,
        1.0,
    );
    surface
}

fn grey(surface: &Surface, x: i32, y: i32) -> f32 {
    255.0 * (1.0 - surface.rgba(x, y)[3])
}

#[test]
fn hard_wet_strokes_keep_the_measured_interior_and_a_gentle_darker_rim() {
    for size in [30.0, 60.0] {
        let surface = paint(size, 1.0);
        let interior = grey(&surface, 250, 100);
        assert!((interior - 105.0).abs() <= 3.0, "{size}px interior {interior}");
        let mut darkest = 255.0f32;
        for y in (100 - size as i32)..=(100 + size as i32) {
            darkest = darkest.min(grey(&surface, 250, y));
        }
        assert!(darkest >= 66.0, "{size}px rim too dark: {darkest}");
        assert!(darkest < interior - 3.0, "{size}px missing darker rim: {darkest} vs {interior}");
    }
}

#[test]
fn soft_wet_stroke_has_the_measured_outer_ring_and_falloff() {
    let surface = paint(60.0, 0.0);
    let measured = [189, 145, 78, 66, 78, 92, 100, 104, 105, 103, 98, 88, 75, 64, 94, 159, 199];
    for (y, expected) in (68..=132).step_by(4).zip(measured) {
        let actual = grey(&surface, 100, y);
        assert!((actual - expected as f32).abs() <= 10.0, "y={y}: {actual}, measured {expected}");
    }
    assert!(grey(&surface, 100, 80) < grey(&surface, 100, 100), "outer ring darker than centre");
}
