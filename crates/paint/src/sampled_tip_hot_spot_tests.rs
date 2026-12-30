//! #18234: even sampled axes anchor their middle pixel centre, with fractional scaling preserved.

use photocraft_geom::Point;

use super::*;
use crate::tile::GrayTile;
use crate::{StrokePoint, render_stroke};

fn brush(w: u32, h: u32, size: f32) -> BrushSettings {
    BrushSettings { size, spacing: 0.1, tip: TipShape::Sampled(GrayTile::from_fn(w, h, |_, _| 1.0)).into(), ..BrushSettings::default() }
}

fn paint(b: &BrushSettings, x: f64, y: f64, format: PixelFormat) -> Surface {
    let mut target = Surface::with_default(format, &[1.0, 1.0, 1.0, 1.0]);
    render_stroke(&mut target, b, &[StrokePoint::new(x, y, 1.0)], None, false, 1.0);
    target
}

fn coverage(s: &Surface, x: i32, y: i32) -> f32 {
    1.0 - s.rgba(x, y)[0]
}

fn near(actual: f32, expected: f32) {
    assert!((actual - expected).abs() <= 0.5 / 255.0 + 1e-5, "{actual}, expected {expected}");
}

#[test]
fn an_even_solid_tip_is_crisp_at_a_document_pixel_centre() {
    let s = paint(&brush(10, 10, 10.0), 30.5, 30.5, PixelFormat::RGBA8);
    for y in 23..37 {
        for x in 23..37 {
            assert_eq!(coverage(&s, x, y), if (25..35).contains(&x) && (25..35).contains(&y) { 1.0 } else { 0.0 }, "{x},{y}");
        }
    }
}

#[test]
fn fractional_positions_keep_the_measured_bilinear_edge_weights() {
    for format in [PixelFormat::RGBA8, PixelFormat::RGBA16] {
        for (x, left, right, lc, rc) in [(30.0, 24, 34, 0.5, 0.5), (30.25, 24, 34, 0.25, 0.75), (30.75, 25, 35, 0.75, 0.25)] {
            let s = paint(&brush(10, 10, 10.0), x, 30.0, format);
            near(coverage(&s, left, 30), lc);
            near(coverage(&s, right, 30), rc);
            for col in left + 1..right {
                assert_eq!(coverage(&s, col, 30), 1.0);
            }
        }
    }
    let s = paint(&brush(10, 10, 10.0), 30.1, 30.5, PixelFormat::RGBA16);
    near(coverage(&s, 24, 30), 0.4);
    near(coverage(&s, 34, 30), 0.6);
}

#[test]
fn resizing_scales_around_the_source_pixel_hotspot() {
    let s = paint(&brush(10, 10, 15.0), 30.5, 30.5, PixelFormat::RGBA16);
    near(coverage(&s, 22, 30), 2.0 / 3.0);
    for x in 23..37 {
        assert_eq!(coverage(&s, x, 30), 1.0, "{x}");
    }
    near(coverage(&s, 37, 30), 1.0 / 3.0);
    assert_eq!(coverage(&s, 21, 30), 0.0);
    assert_eq!(coverage(&s, 38, 30), 0.0);
}

#[test]
fn odd_axes_keep_their_existing_anchor_independently() {
    for (w, h, size, x0, y0) in [(9, 9, 9.0, 26, 26), (1, 1, 1.0, 30, 30), (10, 9, 10.0, 25, 26), (9, 10, 10.0, 26, 25)] {
        let s = paint(&brush(w, h, size), 30.5, 30.5, PixelFormat::RGBA8);
        for y in 23..37 {
            for x in 23..37 {
                let expected = (x0..x0 + w as i32).contains(&x) && (y0..y0 + h as i32).contains(&y);
                assert_eq!(coverage(&s, x, y), if expected { 1.0 } else { 0.0 }, "{w}x{h}, {x},{y}");
            }
        }
    }
    let s = paint(&brush(1, 1, 1.0), 30.0, 30.0, PixelFormat::RGBA16);
    for y in [29, 30] {
        for x in [29, 30] {
            near(coverage(&s, x, y), 0.25);
        }
    }
}

#[test]
fn explicitly_spaced_strokes_keep_crisp_rows_and_fractional_build_up() {
    for (y, edge) in [(30.5, 0.0), (30.25, 1.0 - 0.75f32.powi(10))] {
        let b = brush(10, 10, 10.0);
        let mut s = Surface::with_default(PixelFormat::RGBA16, &[1.0, 1.0, 1.0, 1.0]);
        render_stroke(&mut s, &b, &[StrokePoint::new(30.5, y, 1.0), StrokePoint::new(70.5, y, 1.0)], None, false, 1.0);
        near(coverage(&s, 50, 24), edge);
        for row in 25..35 {
            assert_eq!(coverage(&s, 50, row), 1.0);
        }
        assert_eq!(coverage(&s, 50, 35), 0.0);
    }
}

fn raster(ctx: &BrushContext, d: &Dab, dual: bool, rect: Rect) -> Vec<f32> {
    let mut out = Vec::new();
    ctx.rasterize(d, dual, rect, &mut out);
    out
}

#[test]
fn unmeasured_transforms_grey_float_and_dual_paths_keep_their_bits() {
    for (source, size) in [(10, 10.0), (4, 128.0)] {
        let b = brush(source, source, size);
        let d = Dab::round(Point::new(30.25, 30.5), size / 2.0, 1.0);
        let rect = Rect::new(0, 0, 70, 70);
        let mut jitter = b.clone();
        jitter.shape_dynamics.enabled = true;
        jitter.shape_dynamics.size.jitter = 0.5;
        let mut dual = b.clone();
        dual.dual_brush.enabled = true;
        dual.dual_brush.tip = TipShape::Sampled(GrayTile::from_fn(10, 10, |_, _| 1.0));
        for (brush, dab, is_dual, fmt) in [
            (BrushSettings { tip: TipShape::Round.into(), ..b.clone() }, d, false, Some(PixelFormat::RGBA8)),
            (b.clone(), Dab { angle: 0.7, ..d }, false, Some(PixelFormat::RGBA8)),
            (b.clone(), Dab { roundness: 0.4, ..d }, false, Some(PixelFormat::RGBA8)),
            (b.clone(), Dab { flip_x: true, ..d }, false, Some(PixelFormat::RGBA8)),
            (b.clone(), Dab { proj_scale: 0.8, ..d }, false, Some(PixelFormat::RGBA8)),
            (b.clone(), d, false, Some(PixelFormat::RGBA32F)),
            (b.clone(), d, false, None),
            (jitter, d, false, Some(PixelFormat::RGBA8)),
            (dual.clone(), d, false, Some(PixelFormat::RGBA8)),
            (dual, d, true, Some(PixelFormat::RGBA8)),
            (BrushSettings { tip: TipShape::Sampled(GrayTile::from_fn(10, 10, |_, _| 0.5)).into(), ..b }, d, false, Some(PixelFormat::RGBA8)),
        ] {
            let old = BrushContext::new(&brush);
            let actual = old.clone().for_format(fmt);
            assert_eq!(
                raster(&actual, &dab, is_dual, rect).iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                raster(&old, &dab, is_dual, rect).iter().map(|v| v.to_bits()).collect::<Vec<_>>()
            );
            assert_eq!(actual.dab_rect(&dab, is_dual), old.dab_rect(&dab, is_dual));
        }
    }
}

#[test]
fn supported_sampling_matches_scalar_oracle_and_its_trimmed_bounds() {
    for (w, h, size) in [(10, 10, 10.0), (10, 9, 15.0), (9, 10, 100.0), (4, 4, 128.0), (1, 4, 128.0), (3, 3, 128.0)] {
        let b = brush(w, h, size);
        let ctx = BrushContext::new(&b).for_format(Some(PixelFormat::RGBA16));
        let d = Dab::round(Point::new(30.1, 30.25), size / 2.0, 1.0);
        let rect = rect_around(&d, size * 2.0);
        let actual = raster(&ctx, &d, false, rect);
        let mut reference = Vec::new();
        ctx.rasterize_reference(&d, false, rect, &mut reference, None);
        assert_eq!(actual, reference);
        let bounds = ctx.dab_rect(&d, false);
        for y in rect.y0..rect.y1 {
            for x in rect.x0..rect.x1 {
                let i = (y - rect.y0) as usize * rect.width() as usize + (x - rect.x0) as usize;
                if x < bounds.x0 || x >= bounds.x1 || y < bounds.y0 || y >= bounds.y1 {
                    assert_eq!(actual[i], 0.0, "sample clipped at {x},{y}");
                }
            }
        }
    }
}

#[test]
fn an_enlarged_small_tip_keeps_coverage_past_the_old_centered_square_in_the_real_stroke() {
    let b = brush(4, 4, 128.0);
    let d = Dab::round(Point::new(128.5, 128.5), 64.0, 1.0);
    let wide = Rect::new(0, 0, 260, 260);
    for format in [PixelFormat::RGBA8, PixelFormat::RGBA16] {
        let ctx = BrushContext::new(&b).for_format(Some(format));
        let full = raster(&ctx, &d, false, wide);
        let i = 128 * wide.width() as usize + 34;
        assert_eq!(full[i], 0.0625, "the full sampler has a bilinear fringe at 34,128");
        let bounds = ctx.dab_rect(&d, false);
        assert!(bounds.x0 <= 34 && bounds.x1 > 34 && bounds.y0 <= 128 && bounds.y1 > 128, "the admitted raster bounds contain that sample: {bounds:?}");
        // This passes through DabGenerator -> raster_pending's bounded sampling -> composition,
        // rather than painting the deliberately oversized diagnostic rectangle above.
        let surface = paint(&b, 128.5, 128.5, format);
        let tolerance = if format == PixelFormat::RGBA8 { 1.0 / 255.0 } else { 1.0 / 65535.0 };
        assert!((coverage(&surface, 34, 128) - 0.0625).abs() <= tolerance + 1e-6, "the real stroke retains the fringe in {format:?}");
        assert!((coverage(&surface, 128, 34) - 0.0625).abs() <= tolerance + 1e-6, "the vertical fringe is retained too");
    }
}

#[test]
fn direction_control_keeps_one_anchor_across_the_axis_aligned_transition() {
    let mut b = brush(10, 10, 40.0);
    b.shape_dynamics.enabled = true;
    b.shape_dynamics.angle.control = crate::Control::Direction;
    // The test needs the exact polyline: a horizontal run, then a tilted one. With smoothing on,
    // corner rounding bends the run into the turn and no dab is exactly horizontal.
    b.smoothing.enabled = false;
    let points = [StrokePoint::new(60.5, 60.5, 1.0), StrokePoint::new(120.5, 60.5, 1.0), StrokePoint::new(180.5, 61.5, 1.0)];
    for format in [PixelFormat::RGBA8, PixelFormat::RGBA16] {
        let mut actual = StrokeRenderer::new(&b, Some(format), 1.0).record_dabs();
        actual.push(&points);
        actual.finish();
        assert!(actual.dabs().iter().any(|d| d.angle == 0.0));
        assert!(actual.dabs().iter().any(|d| d.angle != 0.0));
        // Independent pre-change mapping: formatless BrushContext always uses the geometric anchor.
        let old = BrushContext::new(&b);
        for d in actual.dabs().iter().filter(|d| d.angle == 0.0).take(1).chain(actual.dabs().iter().filter(|d| d.angle != 0.0).take(1)) {
            let rect = rect_around(d, 50.0);
            assert_eq!(raster(&actual.ctx, d, false, rect), raster(&old, d, false, rect), "angle {}", d.angle);
        }
        let mut expected = StrokeRenderer::new(&b, Some(format), 1.0);
        expected.ctx = old;
        expected.push(&points);
        expected.finish();
        let pre = Surface::new(format);
        let mut a = pre.clone();
        let mut e = pre.clone();
        actual.composite(&pre, &mut a, None, false, true);
        expected.composite(&pre, &mut e, None, false, true);
        for y in 30..95 {
            for x in 30..215 {
                assert_eq!(a.pixel(x, y), e.pixel(x, y), "{format:?} at {x},{y}");
            }
        }
    }
}

#[test]
fn flip_jitter_keeps_the_geometric_anchor_for_both_generated_flip_states() {
    let mut b = brush(10, 10, 40.0);
    b.shape_dynamics.enabled = true;
    b.shape_dynamics.flip_x_jitter = true;
    let mut renderer = StrokeRenderer::new(&b, Some(PixelFormat::RGBA16), 1.0).record_dabs();
    renderer.push(&[StrokePoint::new(60.5, 60.5, 1.0), StrokePoint::new(180.5, 60.5, 1.0)]);
    renderer.finish();
    let old = BrushContext::new(&b);
    for flipped in [false, true] {
        let d = renderer.dabs().iter().find(|d| d.flip_x == flipped).expect("both jitter states occur");
        let rect = rect_around(d, 50.0);
        assert_eq!(raster(&renderer.ctx, d, false, rect), raster(&old, d, false, rect), "flip_x={flipped}");
    }
}

#[test]
fn enlarged_odd_tips_keep_the_geometric_bound_and_real_stroke_output() {
    // Original solid masks generated here; the oracle is PhotoCraft's unchanged formatless mapping.
    let region = Rect::new(0, 0, 260, 260);
    for (w, h) in [(1, 1), (1, 3), (3, 1), (3, 3), (9, 9)] {
        let b = brush(w, h, 128.0);
        let d = Dab::round(Point::new(128.5, 128.5), 64.0, 1.0);
        let old = BrushContext::new(&b);
        for format in [PixelFormat::RGBA8, PixelFormat::RGBA16] {
            let actual = old.clone().for_format(Some(format));
            if w == 1 && h == 1 {
                let full = raster(&actual, &d, false, region);
                // The source's bilinear kernel does reach this pixel. The old admitted dab
                // rectangle excludes it, so enabling an unchanged anchor must not paint it.
                near(full[128 * region.width() as usize + 34], 1.0 - 94.0 / 128.0);
            }
            assert_eq!(actual.dab_rect(&d, false), old.dab_rect(&d, false), "{w}×{h} {format:?}");
            let points = [StrokePoint::new(128.5, 128.5, 1.0)];
            let mut expected = StrokeRenderer::new(&b, Some(format), 1.0);
            expected.ctx = old.clone();
            expected.push(&points);
            expected.finish();
            let pre = Surface::with_default(format, &[1.0, 1.0, 1.0, 1.0]);
            let mut expected_surface = pre.clone();
            expected.composite(&pre, &mut expected_surface, None, false, true);
            let surface = paint(&b, 128.5, 128.5, format);
            assert_eq!(surface.read_region(region), expected_surface.read_region(region), "{w}×{h} {format:?}");
            assert_eq!(coverage(&surface, 34, 128), 0.0);
            assert_eq!(coverage(&surface, 128, 34), 0.0);
            assert!(coverage(&surface, 128, 128) > 0.9);
        }
    }
}

#[test]
fn cursor_translation_on_odd_axes_uses_the_renderers_source_hotspot() {
    for (w, h) in [(10, 9), (9, 10), (9, 9), (9, 11)] {
        // Below the defined size the painted tip keeps the same source hotspot (#19087), so the
        // outline keeps the same translation.
        let native = crate::outline::sampled_cursor_offset(&brush(w, h, w.max(h) as f32), Some(PixelFormat::RGBA8));
        for size in [7.0, 5.0, 2.0] {
            assert_eq!(crate::outline::sampled_cursor_offset(&brush(w, h, size), Some(PixelFormat::RGBA8)), native, "{w}x{h}@{size}");
        }
        for size in [w.max(h) as f32, 15.0] {
            for format in [PixelFormat::RGBA8, PixelFormat::RGBA16] {
                let b = brush(w, h, size);
                let offset = crate::outline::sampled_cursor_offset(&b, Some(format)).unwrap();
                let ctx = BrushContext::new(&b).for_format(Some(format));
                let d = Dab::round(Point::new(30.5, 30.5), size / 2.0, 1.0);
                let mips = ctx.tip.as_deref().unwrap();
                assert!(ctx.uses_pixel_hotspot(mips, &d, false));
                let (hx, hy) = ctx.sampled_hotspot(mips, &d, false);
                let scale = 2.0 / w.max(h) as f32;
                // The contour stores source INDEX centres; raster coordinates store texel EDGE
                // space. Check both axes at independent source positions, not a recentered box.
                for (x, y) in [(0.0, 0.0), (2.25, 3.75), (6.0, 7.0)] {
                    let corrected = [(x - w as f32 * 0.5) * scale + offset[0], (y - h as f32 * 0.5) * scale + offset[1]];
                    let rendered = [(x + 0.5 - hx) * scale, (y + 0.5 - hy) * scale];
                    for (outline, raster) in corrected.into_iter().zip(rendered) {
                        assert!((outline - raster).abs() < 1e-6, "{w}x{h}@{size}: {outline} vs {raster}");
                    }
                }
            }
        }
    }
    assert!(
        crate::outline::sampled_cursor_offset(&brush(10, 10, 15.0), Some(PixelFormat::RGBA8)).is_none(),
        "all-even contours are already registered correctly"
    );
    assert!(crate::outline::sampled_cursor_offset(&brush(9, 9, 15.0), Some(PixelFormat::RGBA32F)).is_none(), "float tips keep their prior geometry");
}

#[test]
fn pressure_and_shape_dynamic_tips_keep_the_legacy_hotspot_and_cursor() {
    for (w, h) in [(10, 9), (9, 10), (10, 10)] {
        for kind in ["pressure", "shape-pressure"] {
            let mut b = brush(w, h, 10.0);
            b.pressure_size = kind == "pressure";
            if kind != "pressure" {
                b.shape_dynamics.enabled = true;
                b.shape_dynamics.size.jitter = 0.0;
                if kind == "shape-pressure" {
                    b.shape_dynamics.size.control = crate::Control::PenPressure;
                }
            }
            for pressure in [1.0, 0.25] {
                let stroke = crate::Stroke { brush: b.clone(), points: vec![StrokePoint::new(30.25, 30.5, pressure)] };
                let generated = crate::dabs(&stroke);
                let dab = generated.first().expect("the real dynamics path emits a dab");
                if pressure == 1.0 {
                    assert_eq!(dab.radius, 5.0, "full pressure exercises the native-size gate");
                    assert_eq!((dab.angle, dab.roundness), (0.0, 1.0));
                }
                let legacy = BrushContext::new(&b);
                let rect = Rect::new(18, 18, 43, 43);
                let expected = raster(&legacy, dab, false, rect);
                assert!(expected.iter().any(|&value| value > 0.0));
                for format in [PixelFormat::RGBA8, PixelFormat::RGBA16] {
                    let context = legacy.clone().for_format(Some(format));
                    let mips = context.tip.as_deref().unwrap();
                    assert!(!context.uses_pixel_hotspot(mips, dab, false), "{kind}/{w}x{h}/pressure{pressure}");
                    assert_eq!(context.sampled_hotspot(mips, dab, false), (w as f32 * 0.5, h as f32 * 0.5));
                    assert!(crate::outline::sampled_cursor_offset(&b, Some(format)).is_none());
                    let actual = raster(&context, dab, false, rect);
                    assert!(
                        actual.iter().zip(&expected).all(|(a, e)| a.to_bits() == e.to_bits()),
                        "{kind}/{w}x{h}/pressure{pressure}/{format:?}: preserve formatless legacy sampling"
                    );
                    assert_eq!(context.dab_rect(dab, false), legacy.dab_rect(dab, false));
                }
            }
        }
    }
}

#[test]
fn enabled_but_inert_shape_dynamics_keep_static_pixels_and_cursor() {
    for (w, h) in [(10, 9), (9, 10), (10, 10)] {
        for size in [10.0, 15.0] {
            let plain = brush(w, h, size);
            let mut inert = plain.clone();
            inert.shape_dynamics.enabled = true;
            // Minimum and tilt scale have no effect while their controls are Off.
            inert.shape_dynamics.size.minimum = 0.25;
            inert.shape_dynamics.tilt_scale = 2.0;
            for pressure in [1.0, 0.25] {
                let generated = crate::dabs(&crate::Stroke { brush: inert.clone(), points: vec![StrokePoint::new(30.25, 30.5, pressure)] });
                let dab = generated.first().expect("the real inert dynamics path emits a dab");
                assert_eq!((dab.radius, dab.angle, dab.roundness), (size / 2.0, 0.0, 1.0));
                for format in [PixelFormat::RGBA8, PixelFormat::RGBA16] {
                    let ordinary = BrushContext::new(&plain).for_format(Some(format));
                    let context = BrushContext::new(&inert).for_format(Some(format));
                    let rect = Rect::new(18, 18, 43, 43);
                    let actual = raster(&context, dab, false, rect);
                    let expected = raster(&ordinary, dab, false, rect);
                    assert!(
                        actual.iter().zip(&expected).all(|(a, b)| a.to_bits() == b.to_bits()),
                        "{w}x{h}@{size}, pressure {pressure}, {format:?}: enabling inert dynamics preserves static pixels"
                    );
                    let mips = context.tip.as_deref().unwrap();
                    assert!(context.uses_pixel_hotspot(mips, dab, false));
                    assert_eq!(context.sampled_hotspot(mips, dab, false), ordinary.sampled_hotspot(ordinary.tip.as_deref().unwrap(), dab, false));
                    assert_eq!(context.dab_rect(dab, false), ordinary.dab_rect(dab, false));
                    assert_eq!(crate::outline::sampled_cursor_offset(&inert, Some(format)), crate::outline::sampled_cursor_offset(&plain, Some(format)));
                }
            }
        }
    }
}
