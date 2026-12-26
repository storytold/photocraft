//! #28480: Brush Projection lengthens a round tip along the pen's lean, as measured with the reference application.

use photocraft_color::PixelFormat;
use photocraft_geom::{Point, Rect};
use photocraft_raster::Surface;

use crate::StrokePoint;
use crate::brush::{BrushSettings, Control, Dynamic, ShapeDynamics};
use crate::render::{BrushContext, render_stroke};

fn projected(control: Control) -> BrushSettings {
    let shape_dynamics = ShapeDynamics { enabled: true, size: Dynamic::controlled(control), tilt_scale: 2.0, brush_projection: true, ..Default::default() };
    BrushSettings { size: 41.0, hardness: 1.0, shape_dynamics, ..BrushSettings::default() }
}

fn tap(brush: &BrushSettings, tilt_x: f32, tilt_y: f32) -> Surface {
    let mut surface = Surface::new(PixelFormat::RGBA8);
    render_stroke(&mut surface, brush, &[StrokePoint { tilt_x, tilt_y, ..StrokePoint::new(80.5, 80.5, 1.0) }], None, false, 1.0);
    surface
}

/// Width and height of the box around the ink.
fn ink_box(surface: &Surface) -> (i32, i32) {
    ink_box_above(surface, 0.5)
}

/// Width and height of the box around the pixels more opaque than `level`.
fn ink_box_above(surface: &Surface, level: f32) -> (i32, i32) {
    let inked = |x: i32, y: i32| surface.rgba(x, y)[3] > level;
    let span = |hit: &dyn Fn(i32) -> bool| {
        let all: Vec<i32> = (0..161).filter(|&v| hit(v)).collect();
        all.last().zip(all.first()).map_or(0, |(last, first)| last - first + 1)
    };
    (span(&|x| (0..161).any(|y| inked(x, y))), span(&|y| (0..161).any(|x| inked(x, y))))
}

#[test]
fn a_leaning_pen_lengthens_the_dab_along_the_lean() {
    // The measured boxes, read there up to 3 px over the nominal size. The size tilt adds nothing to them.
    for control in [Control::PenPressure, Control::PenTilt] {
        for ((x, y), (wide, tall)) in [
            ((0.0, 0.0), (41, 41)),
            ((45.0, 0.0), (51, 43)),
            ((0.0, 45.0), (43, 51)),
            ((75.0, 0.0), (79, 45)),
            ((45.0, 45.0), (51, 51)),
            ((-45.0, 45.0), (51, 51)),
        ] {
            let (w, h) = ink_box(&tap(&projected(control), x, y));
            assert!(w.abs_diff(wide) <= 4 && h.abs_diff(tall) <= 4, "{control:?} at ({x}, {y}): {w}x{h}, not {wide}x{tall}");
        }
    }
    // A tilt that is no number paints the upright tip.
    assert_eq!(ink_box(&tap(&projected(Control::PenPressure), f32::NAN, 45.0)), (41, 41));
    // A pen leaning right and down lengthens the dab along that diagonal only.
    let diagonal = tap(&projected(Control::PenPressure), 45.0, 45.0);
    assert!(diagonal.rgba(97, 97)[3] > 0.5 && diagonal.rgba(63, 63)[3] > 0.5);
    assert!(diagonal.rgba(97, 63)[3] < 0.5 && diagonal.rgba(63, 97)[3] < 0.5);
}

#[test]
fn a_soft_dab_lengthens_along_the_lean_too() {
    let soft = BrushSettings { hardness: 0.0, ..projected(Control::PenPressure) };
    let (upright_w, upright_h) = ink_box_above(&tap(&soft, 0.0, 0.0), 0.05);
    for (x, y) in [(45.0, 0.0), (0.0, 45.0)] {
        let (w, h) = ink_box_above(&tap(&soft, x, y), 0.05);
        // Longer along the lean than the upright dab, and not narrower across it.
        let (along, across, upright_along, upright_across) = if x > 0.0 { (w, h, upright_w, upright_h) } else { (h, w, upright_h, upright_w) };
        assert!(along > upright_along && across >= upright_across - 1, "soft dab at ({x}, {y}): {w}x{h}, upright {upright_w}x{upright_h}");
    }
}

#[test]
fn a_soft_tilt_scale_dab_is_taller_than_an_upright_one() {
    // Without Brush Projection, Tilt Scale stretches the tip's height; its soft rows keep that height, as the hard ones do.
    for hardness in [0.0, 1.0] {
        let brush = BrushSettings { hardness, ..projected(Control::PenTilt) };
        let brush = BrushSettings { shape_dynamics: ShapeDynamics { brush_projection: false, ..brush.shape_dynamics }, ..brush };
        let (upright_w, upright_h) = ink_box_above(&tap(&brush, 0.0, 0.0), 0.05);
        let (w, h) = ink_box_above(&tap(&brush, 45.0, 0.0), 0.05);
        assert!(h > upright_h && w <= upright_w + 1, "hardness {hardness}: {w}x{h}, upright {upright_w}x{upright_h}");
    }
}

#[test]
fn a_lengthened_dab_keeps_its_soft_ends_and_its_mixer_load() {
    let brush = BrushSettings { hardness: 0.0, ..projected(Control::PenPressure) };
    let dab =
        crate::dabs(&crate::Stroke { brush: brush.clone(), points: vec![StrokePoint { tilt_x: 70.0, tilt_y: 30.0, ..StrokePoint::new(80.5, 80.5, 1.0) }] })[0];
    let ctx = BrushContext::new(&brush);
    let total = |rect: Rect| {
        let mut out = Vec::new();
        ctx.rasterize(&dab, false, rect, &mut out);
        out.iter().sum::<f32>()
    };
    let (inside, all) = (total(ctx.dab_rect(&dab, false)), total(Rect::new(-100, -100, 260, 260)));
    assert!(inside > 0.0 && (all - inside).abs() < 1e-3, "{inside} of {all}");
    // The Mixer Brush's load reaches the long ends, past the upright tip's radius of 20.5 px, and not the sides.
    let load = vec![[1.0; 4]; 64 * 64];
    let dab = crate::Dab { proj_scale: 1.5, ..crate::Dab::round(Point::new(80.5, 80.5), 20.5, 1.0) };
    assert!(crate::mixer::load_at(&load, &dab, 108.0, 80.5)[3] > 0.0);
    assert_eq!(crate::mixer::load_at(&load, &dab, 80.5, 108.0)[3], 0.0);
}
