//! #17701: tiny hard pressure-size Eraser dabs must not pile up to full erasure.

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::retouch::stroke_coverage_within;
use crate::{BrushSettings, Control, Dynamic, Stroke, StrokePoint, StrokeRenderer, TipShape, dabs, render_stroke, tile::GrayTile};

fn eraser(size: f32) -> BrushSettings {
    BrushSettings { size, erase: true, pressure_size: true, spacing: 0.25, ..BrushSettings::default() }
}

fn stroke(brush: BrushSettings, pressure: f32) -> Stroke {
    Stroke { brush, points: vec![StrokePoint::new(100.0, 100.0, pressure), StrokePoint::new(200.0, 100.0, pressure), StrokePoint::new(300.0, 100.0, pressure)] }
}

fn paint(stroke: &Stroke, format: PixelFormat) -> Surface {
    let mut target = Surface::with_default(format, &[0.0, 0.0, 0.0, 1.0]);
    render_stroke(&mut target, &stroke.brush, &stroke.points, None, false, 1.0);
    target
}

fn alpha_rows(surface: &Surface) -> Vec<u8> {
    (0..200).map(|y| (surface.rgba(200, y)[3] * 255.0).round() as u8).filter(|a| *a < 255).collect()
}

#[test]
fn very_light_thirteen_and_forty_one_pixel_tips_only_barely_lower_alpha() {
    for format in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
        for (size, minimum) in [(13.0, 235), (41.0, 225)] {
            let rows = alpha_rows(&paint(&stroke(eraser(size), 0.01), format));
            eprintln!("{size}px at pressure 0.01, {format:?}: remaining alpha {rows:?}");
            assert!(!rows.is_empty());
            assert!(rows.iter().all(|a| *a >= minimum), "size={size}, {format:?}: {rows:?}");
        }
    }
}

#[test]
fn a_thirteen_pixel_tip_at_one_tenth_pressure_has_the_measured_alpha_and_width() {
    for format in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
        let rows = alpha_rows(&paint(&stroke(eraser(13.0), 0.1), format));
        eprintln!("13px at pressure 0.1, {format:?}: remaining alpha {rows:?}");
        assert!((2..=3).contains(&rows.len()), "{format:?}: {rows:?}");
        assert!((65..=100).contains(rows.iter().min().unwrap()), "{format:?}: {rows:?}");
        assert!(rows.iter().all(|a| *a > 0));
    }
}

fn assert_legacy_coverage(stroke: &Stroke) {
    // With erase off, the shared coverage machinery remains the original Brush/History path.
    let reference = Stroke { brush: BrushSettings { erase: false, ..stroke.brush.clone() }, points: stroke.points.clone() };
    let actual = stroke_coverage_within(stroke, 1_000_000).unwrap();
    let old = stroke_coverage_within(&reference, 1_000_000).unwrap();
    assert_eq!(actual.0, old.0);
    assert_eq!(actual.1.iter().map(|v| v.to_bits()).collect::<Vec<_>>(), old.1.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
}

#[test]
fn larger_pressures_and_mouse_keep_the_previous_coverage_and_widths() {
    for pressure in [0.05, 0.25, 0.5, 1.0] {
        let stroke = stroke(eraser(41.0), pressure);
        assert_legacy_coverage(&stroke);
        let rows = alpha_rows(&paint(&stroke, PixelFormat::RGBA8));
        let (touched, cleared) = match pressure {
            0.05 => (4usize, 0usize),
            0.25 => (14, 8),
            0.5 => (24, 18),
            _ => (44, 38),
        };
        assert!(rows.len().abs_diff(touched) <= 1, "pressure={pressure}: {rows:?}");
        if pressure >= 0.25 {
            assert!(rows.iter().filter(|a| **a == 0).count().abs_diff(cleared) <= 1, "pressure={pressure}: {rows:?}");
        }
    }
    assert_legacy_coverage(&stroke(eraser(101.0), 0.02));
    let mut mouse = stroke(eraser(1.0), 1.0);
    mouse.points.iter_mut().for_each(|p| *p = StrokePoint::without_pressure(p.x, p.y));
    assert_legacy_coverage(&mouse);
}

#[test]
fn soft_reduced_flow_pencil_block_sampled_and_smoothed_paths_keep_coverage_bits() {
    let b = eraser(41.0);
    let mut smoothed = b.clone();
    smoothed.smoothing.amount = 0.5;
    for brush in [
        BrushSettings { hardness: 0.5, ..b.clone() },
        BrushSettings { flow: 0.5, ..b.clone() },
        BrushSettings { opacity: 0.5, ..b.clone() },
        BrushSettings { aliased: true, ..b.clone() },
        BrushSettings { aliased: true, square: true, ..b.clone() },
        BrushSettings { tip: TipShape::Sampled(GrayTile::from_f32(1, 1, &[1.0])).into(), ..b.clone() },
        smoothed,
    ] {
        assert_legacy_coverage(&stroke(brush, 0.01));
    }
    let mut fade = b;
    fade.pressure_size = false;
    fade.shape_dynamics.enabled = true;
    fade.shape_dynamics.size = Dynamic { control: Control::Fade, ..Dynamic::default() };
    assert_legacy_coverage(&stroke(fade, 0.01));
}

#[test]
fn small_set_tips_at_high_pressure_keep_the_full_ceiling() {
    for size in [1.0, 1.2] {
        for pressure in [0.5, 0.99, 1.0] {
            let stroke = stroke(eraser(size), pressure);
            assert!(dabs(&stroke).iter().all(|dab| dab.opacity == 1.0), "size={size}, pressure={pressure}");
            assert_legacy_coverage(&stroke);
        }
    }
    let rows = alpha_rows(&paint(&stroke(eraser(1.0), 0.99), PixelFormat::RGBA8));
    assert!(rows.iter().all(|a| *a < 128), "{rows:?}");
}

#[test]
fn ordinary_brush_and_history_dabs_keep_their_original_full_ceiling() {
    let stroke = stroke(BrushSettings { erase: false, ..eraser(41.0) }, 0.01);
    assert!(dabs(&stroke).iter().all(|dab| dab.opacity == 1.0));
    let (rect, cov) = stroke_coverage_within(&stroke, 1_000_000).unwrap();
    let centre = ((100 - rect.y0) as u32 * rect.width() + (200 - rect.x0) as u32) as usize;
    assert_eq!((cov[centre] * 255.0).round() as u8, 146);
}

#[test]
fn incremental_painting_matches_replay_at_each_measured_pressure() {
    let rect = Rect::new(0, 0, 400, 200);
    for (size, pressure) in [(13.0, 0.01), (41.0, 0.01), (13.0, 0.1), (41.0, 0.05)] {
        let stroke = stroke(eraser(size), pressure);
        let expected = paint(&stroke, PixelFormat::RGBA8);
        let pre = Surface::with_default(PixelFormat::RGBA8, &[0.0, 0.0, 0.0, 1.0]);
        let mut live = pre.clone();
        let mut renderer = StrokeRenderer::new(&stroke.brush, Some(PixelFormat::RGBA8), 1.0);
        for point in &stroke.points {
            renderer.push(&[*point]);
        }
        renderer.finish();
        renderer.composite(&pre, &mut live, None, false, true);
        assert_eq!(live.read_region(rect), expected.read_region(rect));
    }
}

#[test]
fn toolbar_pressure_size_overrides_preset_controls_for_the_eraser_ceiling() {
    let reference = stroke(eraser(13.0), 0.01);
    let expected_dabs = dabs(&reference);
    for control in [Control::Fade, Control::PenTilt, Control::StylusWheel] {
        let mut brush = reference.brush.clone();
        brush.shape_dynamics.enabled = true;
        brush.shape_dynamics.size = Dynamic { control, minimum: 0.9, ..Dynamic::default() };
        let actual = stroke(brush, 0.01);
        let generated = dabs(&actual);
        assert_eq!(
            generated.iter().map(|dab| dab.radius.to_bits()).collect::<Vec<_>>(),
            expected_dabs.iter().map(|dab| dab.radius.to_bits()).collect::<Vec<_>>(),
            "{control:?}: toolbar pressure size already overrides the preset diameter and minimum"
        );
        assert_eq!(
            generated.iter().map(|dab| dab.opacity.to_bits()).collect::<Vec<_>>(),
            expected_dabs.iter().map(|dab| dab.opacity.to_bits()).collect::<Vec<_>>(),
            "{control:?}: the ceiling must follow the same effective pressure size"
        );
        for format in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
            let rect = Rect::new(96, 96, 305, 104);
            assert_eq!(
                paint(&actual, format).read_region(rect),
                paint(&reference, format).read_region(rect),
                "{control:?}/{format:?}: preset size control cannot change this pressure-sized Eraser's pixels"
            );
        }
    }
}

#[test]
fn brush_clear_keeps_ordinary_coverage_instead_of_the_eraser_ceiling() {
    let stroke = stroke(eraser(13.0), 0.01);
    for format in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
        let mut clear = StrokeRenderer::new(&stroke.brush, Some(format), 1.0).with_brush_clear(true);
        clear.push(&stroke.points);
        clear.finish();
        let ordinary = BrushSettings { erase: false, ..stroke.brush.clone() };
        let mut reference = StrokeRenderer::new(&ordinary, Some(format), 1.0);
        reference.push(&stroke.points);
        reference.finish();
        assert_eq!(clear.dense_coverage(), reference.dense_coverage(), "{format:?}");
        let pre = Surface::with_default(format, &[0.0, 0.0, 0.0, 1.0]);
        let mut streamed = pre.clone();
        clear.composite(&pre, &mut streamed, None, false, true);
        let mut one_shot = pre;
        crate::render_brush_clear_stroke_clipped(&mut one_shot, &stroke.brush, &stroke.points, None, false, 1.0, None);
        assert_eq!(alpha_rows(&streamed), alpha_rows(&one_shot));
        assert!(alpha_rows(&one_shot).iter().any(|alpha| *alpha < 128), "Clear keeps full coverage: {format:?}");
        assert!(alpha_rows(&paint(&stroke, format)).iter().all(|alpha| *alpha >= 235), "Eraser retains its ceiling: {format:?}");
    }
}

#[test]
fn size_jitter_does_not_turn_high_pressure_into_a_light_pressure_ceiling() {
    use crate::dynamics::{DabBuilder, StepInput};
    use crate::rng::{rand01, stream};
    let seed = (0..10000).find(|seed| 1.0 - rand01(*seed, 0, stream::SIZE) < 0.01).unwrap();
    let mut brush = eraser(13.0);
    brush.seed = seed;
    brush.shape_dynamics.enabled = true;
    brush.shape_dynamics.size.jitter = 1.0;
    let mut outputs = Vec::new();
    for pressure in [0.999, 1.0] {
        let mut dabs = Vec::new();
        DabBuilder::new(&brush).build(
            &StepInput { point: StrokePoint::new(20.0, 20.0, pressure), direction: 0.0, initial_direction: 0.0, step: 0, path: 0.0, timed: false },
            &mut dabs,
        );
        assert_eq!(dabs.len(), 1);
        outputs.push(dabs[0]);
    }
    assert_eq!(outputs[0].radius, outputs[1].radius, "both jittered tips use the same radius floor");
    assert_eq!(outputs[0].opacity, outputs[1].opacity, "size jitter must not create a full-pressure opacity jump");
    assert_eq!(outputs[1].opacity, 1.0);
}
