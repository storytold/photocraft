//! #33045: the Pencil with Dual Brush paints a pixel fully or not at all, however soft the second tip is.

use photocraft_color::PixelFormat;
use photocraft_raster::Surface;

use crate::{BrushSettings, DualBrush, MaskMode, StrokePoint, render_stroke};

/// The alphas of a 40 px Pencil stroke 200 px long with a soft 25 px second tip.
fn alphas(mode: MaskMode, opacity: f32) -> Vec<f32> {
    let dual_brush = DualBrush { enabled: true, size: 25.0, hardness: 0.0, roundness: 1.0, spacing: 0.25, scatter: 0.0, mode, ..DualBrush::default() };
    let brush =
        BrushSettings { size: 40.0, hardness: 1.0, aliased: true, spacing: 0.25, opacity, pressure_size: false, dual_brush, ..BrushSettings::default() };
    let mut surface = Surface::new(PixelFormat::RGBA32F);
    render_stroke(&mut surface, &brush, &[StrokePoint::new(30.5, 30.5, 1.0), StrokePoint::new(230.5, 30.5, 1.0)], None, false, 1.0);
    (0..60).flat_map(|y| (0..260).map(move |x| (x, y))).map(|(x, y)| surface.rgba(x, y)[3]).collect()
}

#[test]
fn soft_second_tip_gives_a_hard_narrower_stroke() {
    let painted = |mode, opacity: f32| {
        let alphas = alphas(mode, opacity);
        assert!(alphas.iter().all(|&a| a == 0.0 || (a - opacity).abs() < 1e-6), "{mode:?} at opacity {opacity} paints one level");
        alphas.iter().filter(|&&a| a > 0.0).count()
    };
    let multiply = painted(MaskMode::Multiply, 1.0);
    // The reference application paints 4304 pixels here; its soft tip builds up a little more along a stroke.
    assert!((multiply as f32 / 4304.0 - 1.0).abs() < 0.1, "{multiply} pixels");
    assert!(multiply < painted(MaskMode::ColorBurn, 1.0), "the soft second tip narrows the stroke");
    // A lower strength stays one flat level instead of falling under the cut.
    assert_eq!(painted(MaskMode::Multiply, 0.3), multiply);
}
