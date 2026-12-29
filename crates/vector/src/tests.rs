use photocraft_color::{Color, PixelFormat, SampleType};
use photocraft_doc::{Fill, FillRule, LineCap, LineJoin, Path, PathOp, ShapeLayer, ShapeStroke, StrokeAlign, Subpath, VectorMask};
use photocraft_geom::Rect;

use crate::*;

fn area(v: &[f32]) -> f64 {
    v.iter().map(|x| f64::from(*x)).sum()
}

fn cov(path: &Path, rect: Rect) -> Vec<f32> {
    path_coverage(path, rect)
}

/// Shape Burst only means something in a stroke: a shape fill carrying it is laid out and sampled
/// as Linear, snapping included.
#[test]
fn a_shape_burst_fill_samples_like_a_linear_one() {
    let fill = |style| Fill::gradient(vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], 30.0, 1.0, style, false);
    let frame = (0.0, 0.0, 4.0, 4.0);
    let burst = Paint::from_fill(&fill(photocraft_doc::GradientStyle::ShapeBurst), frame, frame);
    let linear = Paint::from_fill(&fill(photocraft_doc::GradientStyle::Linear), frame, frame);
    for y in 0..4 {
        for x in 0..4 {
            let (x, y) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            assert_eq!(burst.at(x, y), linear.at(x, y), "({x},{y})");
        }
    }
}

#[test]
fn circle_area_matches_analytic() {
    for r in [3.3, 10.0, 47.5, 200.25] {
        let c = 256.0 + 0.37;
        let p = shapes::ellipse(c - r, c - r, 2.0 * r, 2.0 * r);
        let got = area(&cov(&p, Rect::new(0, 0, 512, 512)));
        let want = std::f64::consts::PI * r * r;
        // The 4-arc Bézier circle overshoots the true circle by up to 0.027% of r.
        assert!((got - want).abs() / want < 0.005, "r={r}: {got} vs {want}");
        if r >= 10.0 {
            assert!((got - want).abs() / want < 0.0015, "r={r}: {got} vs {want}");
        }
    }
}

#[test]
fn rect_area_exact_and_rotated() {
    let p = shapes::rect(10.3, 20.7, 100.45, 50.2);
    let got = area(&cov(&p, Rect::new(0, 0, 200, 100)));
    assert!((got - 100.45 * 50.2).abs() < 1e-2, "{got}");
    // Rotated square: area preserved.
    let rot = p.transform(&photocraft_geom::Affine::rotate(0.4).then(&photocraft_geom::Affine::translate(60.0, 30.0)));
    let got = area(&cov(&rot, Rect::new(-100, -100, 400, 400)));
    assert!((got - 100.45 * 50.2).abs() / (100.45 * 50.2) < 1e-4, "{got}");
}

#[test]
fn coverage_is_tile_independent() {
    let p = shapes::polygon(3.0, 5.0, 90.0, 80.0, 7, 0.45);
    let full = cov(&p, Rect::new(0, 0, 100, 100));
    for (x0, y0) in [(0, 0), (13, 29), (50, 50)] {
        let r = Rect::new(x0, y0, x0 + 37, y0 + 23);
        let part = cov(&p, r);
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let a = full[(y * 100 + x) as usize];
                let b = part[((y - y0) * 37 + (x - x0)) as usize];
                assert!((a - b).abs() < 1e-5);
            }
        }
    }
}

/// Pentagram drawn as one self-intersecting subpath.
fn pentagram() -> Path {
    let pts: Vec<(f64, f64)> = (0..5)
        .map(|i| {
            let a = -std::f64::consts::FRAC_PI_2 + std::f64::consts::TAU * (i * 2 % 5) as f64 / 5.0;
            (50.0 + 40.0 * a.cos(), 50.0 + 40.0 * a.sin())
        })
        .collect();
    Path::new(vec![Subpath::polygon(&pts)])
}

#[test]
fn even_odd_vs_non_zero() {
    let r = Rect::new(0, 0, 100, 100);
    let nz = cov(&pentagram(), r);
    let mut eo_path = pentagram();
    eo_path.fill_rule = FillRule::EvenOdd;
    let eo = cov(&eo_path, r);
    // Centre: filled with non-zero (winding 2), empty with even-odd.
    assert_eq!(nz[50 * 100 + 50], 1.0);
    assert_eq!(eo[50 * 100 + 50], 0.0);
    // A star tip is filled with both.
    assert_eq!(nz[16 * 100 + 50], 1.0);
    assert_eq!(eo[16 * 100 + 50], 1.0);
    assert!(area(&nz) > area(&eo) + 500.0);
    // Non-zero area − even-odd area = the inner pentagon (circumradius R·cos72°/cos36°).
    let r_in = 40.0 * 72f64.to_radians().cos() / 36f64.to_radians().cos();
    let inner_pent = 2.5 * r_in * r_in * (72f64.to_radians()).sin();
    assert!(((area(&nz) - area(&eo)) - inner_pent).abs() / inner_pent < 0.01, "{} vs {inner_pent}", area(&nz) - area(&eo));
}

fn two_squares(op: PathOp) -> Path {
    Path::new(vec![shapes::rect(10.0, 10.0, 40.0, 40.0).subpaths.remove(0), shapes::rect(30.0, 30.0, 40.0, 40.0).subpaths.remove(0).with_op(op)])
}

#[test]
fn boolean_ops_areas() {
    let r = Rect::new(0, 0, 100, 100);
    let a = |op| area(&cov(&two_squares(op), r));
    assert!((a(PathOp::Combine) - (1600.0 * 2.0 - 400.0)).abs() < 1e-2);
    assert!((a(PathOp::Subtract) - 1200.0).abs() < 1e-2);
    assert!((a(PathOp::Intersect) - 400.0).abs() < 1e-2);
    assert!((a(PathOp::Exclude) - 2400.0).abs() < 1e-2);
    // Order matters: the first subpath is always combined.
    let mut p = two_squares(PathOp::Combine);
    p.subpaths[0].op = PathOp::Subtract;
    assert!((area(&cov(&p, r)) - 2800.0).abs() < 1e-2);
    // Inversion.
    let mut inv = two_squares(PathOp::Intersect);
    inv.inverted = true;
    assert!((area(&cov(&inv, r)) - (10000.0 - 400.0)).abs() < 1e-2);
    // Donut: circle minus a smaller circle (exact booleans, even with overlapping AA edges).
    let mut d = shapes::ellipse(10.0, 10.0, 80.0, 80.0);
    d.subpaths.push(shapes::ellipse(30.0, 30.0, 40.0, 40.0).subpaths.remove(0).with_op(PathOp::Subtract));
    let want = std::f64::consts::PI * (1600.0 - 400.0);
    assert!((area(&cov(&d, r)) - want).abs() / want < 0.002);
}

fn stroke_area(path: &Path, st: &StrokeStyle) -> f64 {
    let r = stroke_rasterizer(path, st, DEFAULT_TOLERANCE);
    area(&r.render(Rect::new(-50, -50, 250, 250)))
}

#[test]
fn stroke_widths_caps_and_joins() {
    let line = Path::new(vec![Subpath::polyline(&[(20.0, 50.0), (120.0, 50.0)])]);
    let st = |w: f64, cap| StrokeStyle { width: w, cap, ..Default::default() };
    // Butt: exactly length × width.
    for w in [1.0, 2.5, 10.0] {
        assert!((stroke_area(&line, &st(w, LineCap::Butt)) - 100.0 * w).abs() < 1e-2, "w={w}");
    }
    // Square adds w/2 at both ends; round adds a disc.
    assert!((stroke_area(&line, &st(10.0, LineCap::Square)) - 110.0 * 10.0).abs() < 1e-2);
    let round = stroke_area(&line, &st(10.0, LineCap::Round));
    assert!((round - (1000.0 + std::f64::consts::PI * 25.0)).abs() < 0.5, "{round}");
    // Right-angle polyline: miter fills the full corner square, bevel half, round a quarter disc.
    let l = Path::new(vec![Subpath::polyline(&[(20.0, 20.0), (120.0, 20.0), (120.0, 120.0)])]);
    let j = |join| stroke_area(&l, &StrokeStyle { width: 10.0, join, ..Default::default() });
    let base = 2.0 * 100.0 * 10.0;
    let miter = j(LineJoin::Miter);
    let bevel = j(LineJoin::Bevel);
    let roundj = j(LineJoin::Round);
    // Two 100×10 bars share the inner 5×5 quarter; the outer 5×5 corner is the join.
    assert!((miter - (base - 25.0 + 25.0)).abs() < 1e-2, "{miter}");
    assert!((bevel - (base - 25.0 + 12.5)).abs() < 1e-2, "{bevel}");
    assert!((roundj - (base - 25.0 + std::f64::consts::PI * 25.0 / 4.0)).abs() < 0.1, "{roundj}");
    // Miter limit: a very sharp angle falls back to bevel.
    let sharp = Path::new(vec![Subpath::polyline(&[(0.0, 0.0), (100.0, 5.0), (0.0, 10.0)])]);
    let lim = |m| stroke_area(&sharp, &StrokeStyle { width: 4.0, join: LineJoin::Miter, miter_limit: m, ..Default::default() });
    assert!(lim(100.0) > lim(4.0) + 10.0);
}

#[test]
fn closed_rect_stroke_and_alignment() {
    let sq = shapes::rect(20.0, 20.0, 100.0, 100.0);
    let st = StrokeStyle { width: 10.0, ..Default::default() };
    // Centred miter stroke of a closed square: outer 110² minus inner 90².
    assert!((stroke_area(&sq, &st) - (110.0f64.powi(2) - 90.0f64.powi(2))).abs() < 1e-2);
    let shape = |align| ShapeLayer {
        path: sq.clone(),
        fill: None,
        stroke: Some(ShapeStroke { width: 10.0, paint: Fill::Solid(Color::BLACK), align, ..Default::default() }),
        ..Default::default()
    };
    let alpha_area = |sh: &ShapeLayer| {
        let rgba = CompiledShape::new(sh, DEFAULT_TOLERANCE, Rect::new(0, 0, 150, 150)).render_rgba(Rect::new(0, 0, 150, 150));
        rgba.iter().map(|p| f64::from(p[3])).sum::<f64>()
    };
    assert!((alpha_area(&shape(StrokeAlign::Inside)) - (100.0f64.powi(2) - 80.0f64.powi(2))).abs() < 0.05);
    assert!((alpha_area(&shape(StrokeAlign::Outside)) - (120.0f64.powi(2) - 100.0f64.powi(2))).abs() < 0.05);
    assert!((alpha_area(&shape(StrokeAlign::Center)) - (110.0f64.powi(2) - 90.0f64.powi(2))).abs() < 0.05);
}

#[test]
fn aligned_dashes_keep_width_units_and_open_paths_stay_centered() {
    let clip = Rect::new(0, 0, 100, 100);
    let square = shapes::rect(10.0, 10.0, 80.0, 80.0);
    for (align, y, other_y) in [(StrokeAlign::Inside, 11, 7), (StrokeAlign::Center, 9, 6), (StrokeAlign::Outside, 7, 11)] {
        let sh = ShapeLayer {
            path: square.clone(),
            stroke: Some(ShapeStroke { width: 4.0, align, dashes: vec![2.0, 2.0], ..Default::default() }),
            ..Default::default()
        };
        let rgba = CompiledShape::new(&sh, DEFAULT_TOLERANCE, clip).render_rgba(clip);
        assert!(rgba[(y * 100 + 13) as usize][3] > 0.99);
        assert!(rgba[(y * 100 + 21) as usize][3] < 0.01);
        assert!(rgba[(other_y * 100 + 13) as usize][3] < 0.01);
    }
    let open = Path::new(vec![Subpath::polyline(&[(10.0, 50.0), (90.0, 50.0)])]);
    let render = |align| {
        let sh =
            ShapeLayer { path: open.clone(), stroke: Some(ShapeStroke { width: 4.0, align, cap: LineCap::Round, ..Default::default() }), ..Default::default() };
        CompiledShape::new(&sh, DEFAULT_TOLERANCE, clip).render_rgba(clip)
    };
    assert_eq!(render(StrokeAlign::Center), render(StrokeAlign::Inside));
    assert_eq!(render(StrokeAlign::Center), render(StrokeAlign::Outside));
}

#[test]
fn dashes_cover_expected_fraction() {
    let line = Path::new(vec![Subpath::polyline(&[(0.0, 50.0), (120.0, 50.0)])]);
    let st = StrokeStyle { width: 4.0, dashes: vec![8.0, 4.0], ..Default::default() };
    // 120 px = 10 periods of 12 px, 8 on each.
    assert!((stroke_area(&line, &st) - 80.0 * 4.0).abs() < 1e-2);
    // Photoshop-style dash units (multiples of width) via stroke_style.
    let s = stroke_style(&ShapeStroke { width: 4.0, dashes: vec![2.0, 1.0], ..Default::default() });
    assert_eq!(s.dashes, vec![8.0, 4.0]);
    // Round caps on zero-length dashes draw dots.
    let dots = StrokeStyle { width: 4.0, cap: LineCap::Round, dashes: vec![0.0, 12.0], ..Default::default() };
    let a = stroke_area(&line, &dots);
    let one = std::f64::consts::PI * 4.0;
    assert!(a > 9.0 * one && a < 11.5 * one, "{a}");
}

#[test]
fn render_shape_formats_and_paint() {
    let sh = ShapeLayer {
        path: shapes::rect(2.0, 2.0, 10.0, 10.0),
        fill: Some(Fill::Solid(Color::rgb(1.0, 0.0, 0.0))),
        stroke: Some(ShapeStroke { width: 2.0, paint: Fill::Solid(Color::rgb(0.0, 0.0, 1.0)), ..Default::default() }),
        ..Default::default()
    };
    for sample in SampleType::ALL {
        for mode in [photocraft_color::ColorMode::Rgb, photocraft_color::ColorMode::Grayscale, photocraft_color::ColorMode::Cmyk] {
            let fmt = PixelFormat::new(mode, sample, true);
            let s = render_shape(&sh, fmt, Rect::new(0, 0, 20, 20));
            assert_eq!(s.format(), fmt);
            assert_eq!(s.content_bounds(), Rect::new(1, 1, 13, 13));
            let centre = photocraft_raster::to_rgba(&fmt, &s.pixel(7, 7));
            let edge = photocraft_raster::to_rgba(&fmt, &s.pixel(2, 7));
            assert!((centre[3] - 1.0).abs() < 1e-3);
            if mode == photocraft_color::ColorMode::Rgb {
                assert!(centre[0] > 0.99 && centre[2] < 0.01);
                assert!(edge[2] > 0.99, "{edge:?}");
            }
        }
    }
    // Clip: nothing outside.
    let s = render_shape(&sh, PixelFormat::RGBA8, Rect::new(0, 0, 5, 5));
    assert_eq!(s.content_bounds(), Rect::new(1, 1, 5, 5));
}

#[test]
fn native_cmyk_shape_drops_invisible_ink_in_alpha_free_output() {
    let ink = [1.0, 0.0, 0.0, 0.0];
    let canvas = Rect::new(0, 0, 20, 20);
    let format = PixelFormat::new(ColorMode::Cmyk, SampleType::U8, false);
    let mut shape = ShapeLayer {
        path: shapes::rect(2.0, 2.0, 10.0, 10.0),
        fill: Some(Fill::Solid(Color { mode: ColorMode::Cmyk, c: ink, alpha: 0.0 })),
        ..Default::default()
    };

    let transparent = render_shape(&shape, format, canvas);
    assert_eq!(transparent.pixel(7, 7), vec![0.0; 4]);
    assert!(transparent.content_bounds().is_empty());

    shape.fill = Some(Fill::Solid(Color { mode: ColorMode::Cmyk, c: ink, alpha: 1.0 }));
    let opaque = render_shape(&shape, format, canvas);
    assert_eq!(opaque.pixel(7, 7), ink);
}

#[test]
fn gradient_fill_spans_bounds() {
    let sh = ShapeLayer {
        path: shapes::rect(0.0, 0.0, 100.0, 10.0),
        fill: Some(Fill::gradient(vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], 0.0, 1.0, photocraft_doc::GradientStyle::Linear, false)),
        ..Default::default()
    };
    let rgba = CompiledShape::new(&sh, DEFAULT_TOLERANCE, Rect::new(0, 0, 100, 10)).render_rgba(Rect::new(0, 0, 100, 10));
    assert!(rgba[0][0] < 0.02 && rgba[99][0] > 0.98 && (rgba[50][0] - 0.505).abs() < 0.02);
}

/// A gradient fill with every non-default field, rendered through `Paint`: the expectations
/// below are hand-derived (the compositor's own rendering is checked against them by the
/// parity tests in `photocraft-compose`).
fn grad(fill: Fill, canvas: Rect) -> Vec<[f32; 4]> {
    let sh = ShapeLayer { path: shapes::rect(0.0, 0.0, 100.0, 10.0), fill: Some(fill), ..Default::default() };
    let c = Rect::new(0, 0, canvas.x1.min(100), canvas.y1.min(10));
    CompiledShape::new(&sh, DEFAULT_TOLERANCE, canvas).render_rgba(c)
}

#[test]
fn gradient_midpoints_opacity_stops_offset_and_sorted_stops() {
    // Linear 0° over the path's 100 × 10 bounds: t is the pixel's left corner / 100, so pixel
    // x sits at t = x / 100.
    let g = |midpoints: Vec<f32>, opacity_stops: Vec<(f32, f32)>, offset: (f32, f32), stops: Vec<(f32, Color)>| Fill::Gradient {
        aspect_ratio: 1.0,
        stops,
        angle: 0.0,
        scale: 1.0,
        style: photocraft_doc::GradientStyle::Linear,
        reverse: false,
        opacity_stops,
        midpoints,
        offset,
        dither: false,
        align: true,
        interpolation: None,
    };
    // Midpoint 0.25: the colour is half-way at t = 0.25 (pixel 25).
    let px = grad(g(vec![0.25], vec![], (0.0, 0.0), vec![(0.0, Color::BLACK), (1.0, Color::WHITE)]), Rect::new(0, 0, 100, 10));
    assert!((px[25][0] - 0.5).abs() < 1e-3, "{}", px[25][0]);
    // Opacity stop ramp 1 → 0.5: alpha at t = 0.25 is 0.875.
    let px = grad(g(vec![], vec![(0.0, 1.0), (1.0, 0.5)], (0.0, 0.0), vec![(0.0, Color::BLACK), (1.0, Color::WHITE)]), Rect::new(0, 0, 100, 10));
    assert!((px[25][3] - 0.875).abs() < 1e-3, "{}", px[25][3]);
    // Centre offset half a frame right: t = 0 moves to x = 50, so pixel 75 sits at t = 0.25.
    let px = grad(g(vec![], vec![], (0.5, 0.0), vec![(0.0, Color::BLACK), (1.0, Color::WHITE)]), Rect::new(0, 0, 100, 10));
    assert!(px[25][0] < 0.01 && (px[75][0] - 0.25).abs() < 1e-3, "{} {}", px[25][0], px[75][0]);
    // Unsorted stops are sorted by location: black still left, white right.
    let px = grad(g(vec![], vec![], (0.0, 0.0), vec![(1.0, Color::WHITE), (0.0, Color::BLACK)]), Rect::new(0, 0, 100, 10));
    assert!(px[1][0] < 0.02 && px[98][0] > 0.97, "{} {}", px[1][0], px[98][0]);
}

#[test]
fn gradient_without_align_with_layer_uses_the_canvas_frame() {
    let canvas = Rect::new(0, 0, 200, 10);
    let g = |align: bool| Fill::Gradient {
        aspect_ratio: 1.0,
        stops: vec![(0.0, Color::BLACK), (1.0, Color::WHITE)],
        angle: 0.0,
        scale: 1.0,
        style: photocraft_doc::GradientStyle::Linear,
        reverse: false,
        opacity_stops: vec![],
        midpoints: vec![],
        offset: (0.0, 0.0),
        dither: false,
        align,
        interpolation: None,
    };
    // Aligned: the 100-px path bounds are the frame, pixel 55 sits at t = 0.55.
    let px = grad(g(true), canvas);
    assert!((px[55][0] - 0.55).abs() < 1e-3, "{}", px[55][0]);
    // Not aligned: the 200-px canvas is the frame, the same pixel sits at t = 0.275.
    let px = grad(g(false), canvas);
    assert!((px[55][0] - 0.275).abs() < 1e-3, "{}", px[55][0]);
}

#[test]
fn gradient_dither_is_deterministic_and_one_level() {
    let g = |dither: bool| Fill::Gradient {
        aspect_ratio: 1.0,
        stops: vec![(0.0, Color::BLACK), (1.0, Color::WHITE)],
        angle: 30.0,
        scale: 1.3,
        style: photocraft_doc::GradientStyle::Radial,
        reverse: false,
        opacity_stops: vec![],
        midpoints: vec![],
        offset: (0.1, -0.1),
        dither,
        align: true,
        interpolation: None,
    };
    let a = grad(g(true), Rect::new(0, 0, 100, 10));
    let b = grad(g(true), Rect::new(0, 0, 100, 10));
    assert_eq!(a, b, "dither must be deterministic");
    let plain = grad(g(false), Rect::new(0, 0, 100, 10));
    let mut max = 0.0f32;
    let mut changed = 0;
    for (p, q) in a.iter().zip(&plain) {
        max = max.max((p[0] - q[0]).abs());
        changed += usize::from((p[0] - q[0]).abs() > 1e-6);
    }
    assert!(changed > 0 && max <= 1.0 / 255.0 + 1e-6, "changed={changed} max={max}");
}

#[test]
fn coverage_surface_and_vector_mask_values() {
    let p = shapes::rect(10.0, 10.0, 20.0, 20.0);
    let r = fill_rasterizer(&p, DEFAULT_TOLERANCE);
    let s = coverage_surface(&r, PixelFormat::GRAY8, Rect::new(0, 0, 300, 300));
    assert_eq!(s.content_bounds(), Rect::new(10, 10, 30, 30));
    assert_eq!(s.tile_count(), 1);
    let mut inv = p.clone();
    inv.inverted = true;
    let si = coverage_surface(&fill_rasterizer(&inv, DEFAULT_TOLERANCE), PixelFormat::GRAY8, Rect::new(0, 0, 40, 40));
    assert_eq!(si.sample_channel(0, 0, 0), 1.0);
    assert_eq!(si.sample_channel(15, 15, 0), 0.0);
    let mut vm = VectorMask::new(p);
    vm.density = 0.25;
    let v = vector_mask_values(&vm, Rect::new(0, 0, 40, 40));
    assert!((v[0] - 0.75).abs() < 1e-6 && (v[15 * 40 + 15] - 1.0).abs() < 1e-6);
    vm.enabled = false;
    assert!(vector_mask_values(&vm, Rect::new(0, 0, 4, 4)).iter().all(|x| *x == 1.0));
    // Empty vector masks reveal all (hide all when inverted).
    let mut empty = VectorMask::new(Path::default());
    assert!(vector_mask_values(&empty, Rect::new(0, 0, 4, 4)).iter().all(|x| *x == 1.0));
    empty.path.inverted = true;
    assert!(vector_mask_values(&empty, Rect::new(0, 0, 4, 4)).iter().all(|x| *x == 0.0));
}

#[test]
fn sequential_vector_masks_match_parallel_rendering() {
    let rect = Rect::new(-3, -7, 510, 250);
    let mut path = shapes::ellipse(10.25, 8.75, 470.0, 220.0);
    path.subpaths.push(shapes::rect(200.5, 90.25, 45.0, 50.0).subpaths.remove(0).with_op(PathOp::Subtract));
    for inverted in [false, true] {
        for density in [0.0, 0.25, 1.0] {
            path.inverted = inverted;
            let mut mask = VectorMask::new(path.clone());
            mask.density = density;
            let compiled = CompiledVectorMask::new(&mask);
            assert_eq!(compiled.render_sequential(rect), compiled.render(rect));
        }
    }
    let compiled = CompiledVectorMask::new(&VectorMask::new(path.clone()));
    for empty in [Rect::EMPTY, Rect::new(1, 1, 1, 10), Rect::new(1, 1, 10, 1)] {
        assert_eq!(compiled.render_sequential(empty), compiled.render(empty));
    }
    let mut empty = VectorMask::new(Path::default());
    for inverted in [false, true] {
        empty.path.inverted = inverted;
        let compiled = CompiledVectorMask::new(&empty);
        assert_eq!(compiled.render_sequential(rect), compiled.render(rect));
    }
    let mut disabled = VectorMask::new(path);
    disabled.enabled = false;
    let compiled = CompiledVectorMask::new(&disabled);
    assert_eq!(compiled.render_sequential(rect), compiled.render(rect));
    assert_eq!(compiled.render_sequential(Rect::EMPTY), compiled.render(Rect::EMPTY));
}

fn iou(a: &[f32], b: &[f32]) -> f64 {
    let (mut i, mut u) = (0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        i += f64::from(x.min(*y));
        u += f64::from(x.max(*y));
    }
    i / u.max(1e-9)
}

#[test]
fn trace_roundtrip_iou() {
    let rect = Rect::new(0, 0, 160, 120);
    // Antialiased donut + a hard rectangle, as a selection would hold.
    let mut src = shapes::ellipse(10.0, 10.0, 90.0, 90.0);
    src.subpaths.push(shapes::ellipse(35.0, 35.0, 40.0, 40.0).subpaths.remove(0).with_op(PathOp::Subtract));
    src.subpaths.push(shapes::rect(110.0, 20.0, 40.0, 80.0).subpaths.remove(0));
    let mask = cov(&src, rect);
    for tol in [0.5, 1.0, 2.0] {
        let traced = trace::trace_mask(&mask, rect, 0.0, tol);
        assert_eq!(traced.subpaths.len(), 3, "tol {tol}");
        let back = cov(&traced, rect);
        let v = iou(&mask, &back);
        assert!(v > 0.98, "tol {tol}: IoU {v}");
        let knots: usize = traced.subpaths.iter().map(|s| s.knots.len()).sum();
        assert!(knots < 60, "tol {tol}: {knots} knots");
    }
    // Hard-edged (binary) mask.
    let hard: Vec<f32> = mask.iter().map(|v| if *v >= 0.5 { 1.0 } else { 0.0 }).collect();
    let back = cov(&trace::trace_mask(&hard, rect, 0.0, 1.0), rect);
    assert!(iou(&hard, &back) > 0.98);
}

/// Performance on a 6016² canvas (run with `--release --ignored --nocapture`).
#[test]
#[ignore]
fn perf_6016() {
    let canvas = Rect::new(0, 0, 6016, 6016);
    // A complex path: 400-point star spiral with curves (Bézier knots).
    let mut knots = Vec::new();
    let n = 2000;
    for i in 0..n {
        let t = i as f64 / n as f64 * std::f64::consts::TAU;
        let r = 2400.0 + 500.0 * (t * 37.0).sin() + 200.0 * (t * 101.0).cos();
        let (x, y) = (3008.0 + r * t.cos(), 3008.0 + r * t.sin());
        let d = 6.0;
        knots.push(photocraft_doc::Knot::smooth(
            photocraft_geom::Point::new(x, y),
            photocraft_geom::Point::new(x - d * t.sin(), y + d * t.cos()),
            photocraft_geom::Point::new(x + d * t.sin(), y - d * t.cos()),
        ));
    }
    let mut path = Path::new(vec![Subpath { closed: true, knots, op: PathOp::Combine }]);
    path.subpaths.push(shapes::ellipse(2000.0, 2000.0, 2016.0, 2016.0).subpaths.remove(0).with_op(PathOp::Exclude));
    let sh = ShapeLayer {
        path: path.clone(),
        fill: Some(Fill::Solid(Color::rgb(0.2, 0.5, 0.9))),
        stroke: Some(ShapeStroke { width: 12.0, join: LineJoin::Round, dashes: vec![3.0, 2.0], ..Default::default() }),
        ..Default::default()
    };
    let t = std::time::Instant::now();
    let r = fill_rasterizer(&path, DEFAULT_TOLERANCE);
    let c = r.render(canvas);
    let fill_ms = t.elapsed().as_secs_f64() * 1000.0;
    let st = stroke_style(sh.stroke.as_ref().unwrap());
    let t = std::time::Instant::now();
    let lines = flatten_path(&path, 0.04);
    let polys = stroke_polygons(&lines, &st, 0.01);
    eprintln!(
        "flatten+pieces {:.0} ms: {} polylines {} pts, {} pieces {} verts",
        t.elapsed().as_secs_f64() * 1000.0,
        lines.len(),
        lines.iter().map(|l| l.pts.len()).sum::<usize>(),
        polys.len(),
        polys.iter().map(|p| p.len()).sum::<usize>()
    );
    let t = std::time::Instant::now();
    let sr = stroke_rasterizer(&path, &st, DEFAULT_TOLERANCE);
    let sc = sr.render(canvas);
    let stroke_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = std::time::Instant::now();
    let s = render_shape(&sh, PixelFormat::RGBA8, canvas);
    let shape_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = std::time::Instant::now();
    let s16 = render_shape(&sh, PixelFormat::RGBA16, canvas);
    let shape16_ms = t.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "6016²: fill coverage {fill_ms:.0} ms (area {:.0}), stroke coverage {stroke_ms:.0} ms (area {:.0}), shape→RGBA8 surface {shape_ms:.0} ms ({} tiles), RGBA16 {shape16_ms:.0} ms",
        area(&c),
        area(&sc),
        s.tile_count()
    );
    assert!(s16.tile_count() > 0);
}

#[test]
fn joined_subpaths_fill_as_one_component() {
    // An outer square and an inner one wound the other way: as one component (PSD operation
    // -1 after the first record) the inner one is a hole; as separate "combine" shapes it isn't.
    let outer = Subpath::polygon(&[(2.0, 2.0), (18.0, 2.0), (18.0, 18.0), (2.0, 18.0)]);
    let inner = Subpath::polygon(&[(6.0, 6.0), (6.0, 14.0), (14.0, 14.0), (14.0, 6.0)]);
    let r = Rect::new(0, 0, 20, 20);
    let joined = Path::new(vec![outer.clone(), inner.clone().with_op(PathOp::Join)]);
    let v = cov(&joined, r);
    assert_eq!(v[10 * 20 + 10], 0.0, "hole");
    assert_eq!(v[4 * 20 + 4], 1.0);
    assert!((area(&v) - (256.0 - 64.0)).abs() < 1e-3);
    let separate = Path::new(vec![outer.clone(), inner.clone()]);
    assert_eq!(cov(&separate, r)[10 * 20 + 10], 1.0);
    assert_eq!(joined.components(), vec![0..2]);
    assert_eq!(separate.components(), vec![0..1, 1..2]);
    // A component after a joined one starts afresh with its own operation.
    let cut = Subpath::polygon(&[(0.0, 0.0), (20.0, 0.0), (20.0, 4.0), (0.0, 4.0)]).with_op(PathOp::Subtract);
    let p = Path::new(vec![outer, inner.with_op(PathOp::Join), cut]);
    assert_eq!(p.components(), vec![0..2, 2..3]);
    let v = cov(&p, r);
    assert_eq!(v[3 * 20 + 10], 0.0);
    assert_eq!(v[5 * 20 + 10], 1.0);
    // A lone joined subpath acts as the first component.
    let lone = Path::new(vec![Subpath::polygon(&[(2.0, 2.0), (8.0, 2.0), (8.0, 8.0)]).with_op(PathOp::Join)]);
    assert_eq!(cov(&lone, r)[3 * 20 + 6], 1.0);
}

/// Content bounds of a filled shape rendered as a layer (every depth) and as a selection
/// (every depth); they must all equal `want`.
fn assert_rendered_bounds(path: &Path, want: Rect, what: &str) {
    let canvas = Rect::new(0, 0, 1920, 1080);
    let sh = ShapeLayer { path: path.clone(), fill: Some(Fill::Solid(Color::rgb(0.0, 0.0, 1.0))), ..Default::default() };
    for sample in SampleType::ALL {
        let fmt = PixelFormat::new(photocraft_color::ColorMode::Rgb, sample, true);
        assert_eq!(render_shape(&sh, fmt, canvas).content_bounds(), want, "{what}: layer {sample:?}");
        let sel = coverage_surface(&fill_rasterizer(path, DEFAULT_TOLERANCE), PixelFormat::new(photocraft_color::ColorMode::Grayscale, sample, false), canvas);
        assert_eq!(sel.content_bounds(), want, "{what}: selection {sample:?}");
    }
}

#[test]
fn curved_shape_bounds_are_exact() {
    // Issue #2537: f32 round-off left ~1e-7 coverage just right of curved edges, so curved
    // shapes reported bounds one pixel too wide. Rectangles never showed it.
    let p = |x: f64, y: f64| photocraft_geom::Point::new(x, y);
    // An asymmetric Bézier blob whose extremes lie on its anchors (axis-parallel handles).
    let blob = Path::new(vec![Subpath {
        closed: true,
        knots: vec![
            photocraft_doc::Knot::smooth(p(60.0, 0.0), p(30.0, 0.0), p(80.0, 0.0)),
            photocraft_doc::Knot::smooth(p(100.0, 45.0), p(100.0, 20.0), p(100.0, 70.0)),
            photocraft_doc::Knot::smooth(p(40.0, 100.0), p(75.0, 100.0), p(15.0, 100.0)),
            photocraft_doc::Knot::smooth(p(0.0, 55.0), p(0.0, 85.0), p(0.0, 25.0)),
        ],
        op: Default::default(),
    }]);
    let cases = [
        ("ellipse", shapes::ellipse(0.0, 0.0, 100.0, 100.0), Rect::new(0, 0, 100, 100)),
        ("ellipse 600", shapes::ellipse(660.0, 240.0, 600.0, 600.0), Rect::new(660, 240, 1260, 840)),
        ("ellipse at x.5", shapes::ellipse(10.5, 10.0, 100.0, 100.0), Rect::new(10, 10, 111, 110)),
        ("rounded rect", shapes::rounded_rect(0.0, 0.0, 100.0, 100.0, [20.0; 4]), Rect::new(0, 0, 100, 100)),
        // Outer vertices at x = 50 ± 50·cos 18° (2.45, 97.55), lowest at y = 50 + 50·sin 54° (90.45).
        ("star", shapes::polygon(0.0, 0.0, 100.0, 100.0, 5, 0.5), Rect::new(2, 0, 98, 91)),
        ("custom path", blob, Rect::new(0, 0, 100, 100)),
        ("rect", shapes::rect(0.0, 0.0, 100.0, 100.0), Rect::new(0, 0, 100, 100)),
    ];
    for (what, path, want) in &cases {
        assert_rendered_bounds(path, *want, what);
    }
}

#[test]
fn thin_antialiased_edges_still_count_toward_bounds() {
    // A quarter-pixel overhang and a 1-px bar straddling two columns are real coverage.
    assert_rendered_bounds(&shapes::rect(0.0, 0.0, 100.25, 100.0), Rect::new(0, 0, 101, 100), "quarter overhang");
    assert_rendered_bounds(&shapes::rect(10.5, 0.0, 1.0, 50.0), Rect::new(10, 0, 12, 50), "1-px bar");
    assert_rendered_bounds(&shapes::rect(0.0, 0.0, 100.01, 10.0), Rect::new(0, 0, 101, 10), "1% sliver");
    // At 32-bit even a 1e-4 sliver is kept: only round-off is dropped.
    let r = fill_rasterizer(&shapes::rect(0.0, 0.0, 100.0001, 10.0), DEFAULT_TOLERANCE);
    let c = r.render(Rect::new(0, 0, 102, 10));
    assert!(c[100] > 5e-5 && c[101] == 0.0, "{} {}", c[100], c[101]);
}

#[test]
fn tile_bands_and_band_tiles_near_i32_max_do_not_overflow() {
    let r = Rect::new(0, i32::MAX - 10, 10, i32::MAX);
    let bands = tile_bands(r);
    assert_eq!(bands, vec![r]);

    let band = Rect::new(i32::MAX - 10, 0, i32::MAX, 2);
    let data = vec![1.0f32; (band.width() * band.height()) as usize];
    let tiles = band_tiles(band, &data, 1, |p| p[0] > 0.0);
    assert_eq!(tiles.len(), 1);
    assert_eq!(tiles[0].0, band);
}

#[test]
fn gradient_stops_are_found_by_bisection_and_agree_with_a_scan() {
    let stops: Vec<(f32, [f32; 4])> = (0..=8).map(|i| (i as f32 / 8.0, [i as f32 / 8.0, 0.0, 1.0 - i as f32 / 8.0, 1.0])).collect();
    let scan = |t: f32| {
        let (first, last) = (stops[0], stops[stops.len() - 1]);
        if t <= first.0 {
            return first.1;
        }
        for w in stops.windows(2) {
            if t <= w[1].0 {
                let u = if w[1].0 > w[0].0 { (t - w[0].0) / (w[1].0 - w[0].0) } else { 0.0 };
                return std::array::from_fn(|ch| w[0].1[ch] + (w[1].1[ch] - w[0].1[ch]) * u);
            }
        }
        last.1
    };
    for i in -10..=110 {
        let t = i as f32 / 100.0;
        assert_eq!(sample_color(&stops, &[], t), scan(t), "t = {t}");
    }
    assert_eq!(sample_color(&stops, &[], f32::NAN), stops[8].1, "a NaN position takes the last stop, as before");
    assert_eq!(sample_opacity(&[(0.0, 0.0), (1.0, 1.0)], 0.25), 0.25);
    // A million stops are bisected: this is a per-pixel call.
    let many: Vec<(f32, [f32; 4])> = (0..1_000_000).map(|i| (i as f32 / 1_000_000.0, [0.0; 4])).collect();
    let started = std::time::Instant::now();
    for i in 0..100_000 {
        sample_color(&many, &[], 0.9 + i as f32 * 1e-7);
    }
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}

#[test]
fn feathered_fill_plane_is_bounded_by_the_mask_budget() {
    // 512 MiB / 12 bytes a pixel: about 44.7 Mpx.
    assert!(fits_feather_budget(6000, 7000));
    assert!(!fits_feather_budget(7000, 7000));
    // Two contours at opposite corners of a 300000 px canvas.
    assert!(!fits_feather_budget(300_000, 300_000));
    assert!(!fits_feather_budget(usize::MAX, usize::MAX));
}

/// Cancellable coverage preserves curved boolean geometry, and discards partial scanlines.
#[test]
fn coverage_interrupt_preserves_geometry_and_stops_during_render() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut path = shapes::ellipse(2.3, 3.7, 41.5, 39.2);
    let mut hole = shapes::rect(12.2, 13.1, 8.4, 9.6);
    hole.subpaths[0].op = PathOp::Subtract;
    path.subpaths.extend(hole.subpaths);
    let rect = Rect::new(0, 0, 64, 64);
    for rule in [FillRule::NonZero, FillRule::EvenOdd] {
        path.fill_rule = rule;
        let expected = path_coverage(&path, rect);
        let analytic = std::f64::consts::PI * 20.75 * 19.6 - 8.4 * 9.6;
        assert!((area(&expected) - analytic).abs() / analytic < 0.002);
        assert_eq!(expected[16 * 64 + 16], 0.0, "the subtracted hole remains empty");
        assert_eq!(path_coverage_with(&path, rect, &Interrupt::NONE), Some(expected));
    }
    let cancelled = AtomicBool::new(false);
    let cancel = || cancelled.load(Ordering::Relaxed);
    let progress = |p: f32| {
        if p >= 0.25 {
            cancelled.store(true, Ordering::Relaxed);
        }
    };
    assert!(path_coverage_with(&path, rect, &Interrupt::new(&cancel, &progress)).is_none());
    assert!(cancelled.load(Ordering::Relaxed), "cancellation happened during scanline rendering");
    assert!(path_coverage_with(&path, rect, &Interrupt::cancel_only(&|| true)).is_none());
}

/// Native targets render a large rect in parallel strips; cancellation inside one strip stops
/// them all and discards the partial coverage.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn coverage_interrupt_stops_parallel_strips() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let path = shapes::ellipse(10.0, 10.0, 280.0, 280.0);
    // 300 x 300 is past the parallel threshold (more than 32 rows and 64k pixels).
    let rect = Rect::new(0, 0, 300, 300);
    assert!(path_coverage_with(&path, rect, &Interrupt::NONE).is_some());
    let cancelled = AtomicBool::new(false);
    let cancel = || cancelled.load(Ordering::Relaxed);
    let progress = |p: f32| {
        if p >= 0.25 {
            cancelled.store(true, Ordering::Relaxed);
        }
    };
    assert!(path_coverage_with(&path, rect, &Interrupt::new(&cancel, &progress)).is_none());
    assert!(cancelled.load(Ordering::Relaxed), "cancellation happened during parallel rendering");
}

/// Curve budgeting and tessellation also honor cancellation before rasterization starts.
#[test]
fn flatten_interrupt_stops_during_preparation() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let path = shapes::ellipse(0.0, 0.0, 500.0, 500.0);
    let polls = AtomicUsize::new(0);
    // Budgeting polls once for the subpath and once per segment (5 for an ellipse's 4 curves);
    // the 6th poll is tessellation's first, so this cancels inside `flatten_scaled`.
    let cancel = || polls.fetch_add(1, Ordering::Relaxed) >= 5;
    assert!(flatten::flatten_path_with(&path, DEFAULT_TOLERANCE, &Interrupt::cancel_only(&cancel)).is_none());
    assert_eq!(polls.load(Ordering::Relaxed), 6);
    assert_eq!(flatten::flatten_path_with(&path, DEFAULT_TOLERANCE, &Interrupt::NONE), Some(flatten_path(&path, DEFAULT_TOLERANCE)));
}

/// Review of #23758: a shape skips its render only where every pixel's stored alpha is zero, so the
/// skip matches the render: the fill and stroke add up, and a deeper document keeps fainter alpha.
#[test]
fn a_shape_may_draw_only_with_alpha_the_document_stores() {
    let faint = |alpha: f32| Fill::Solid(Color { alpha, ..Color::rgb(1.0, 0.0, 0.0) });
    let fill = ShapeLayer { fill: Some(faint(0.0015)), ..Default::default() };
    assert!(!shape_may_draw(&fill, SampleType::U8), "8-bit rounds the faint fill to zero");
    assert!(shape_may_draw(&fill, SampleType::U16), "16-bit stores it");
    let both = ShapeLayer { stroke: Some(ShapeStroke { width: 2.0, paint: faint(0.0015), ..Default::default() }), ..fill.clone() };
    assert!(shape_may_draw(&both, SampleType::U8), "fill and stroke together reach a stored level");
    // At the 8-bit half step the render's rounding decides: a fill there under a feather, or a fill and a
    // faint stroke composited, can store 1, so neither skips.
    let edge = ShapeLayer { fill: Some(faint(f32::from_bits(0x3b00_807f))), feather: 2.97, ..Default::default() };
    assert!(shape_may_draw(&edge, SampleType::U8), "a feathered fill at the half step");
    let stroked = ShapeLayer {
        fill: Some(faint(f32::from_bits(0x3aea_1fd8))),
        stroke: Some(ShapeStroke { width: 2.0, paint: faint(f32::from_bits(0x3937_5d10)), ..Default::default() }),
        ..Default::default()
    };
    assert!(shape_may_draw(&stroked, SampleType::U8), "a fill and stroke at the half step");
    let clear = ShapeLayer { fill: Some(faint(0.0)), stroke: Some(ShapeStroke { width: 0.0, ..Default::default() }), ..Default::default() };
    assert!(!shape_may_draw(&clear, SampleType::F32), "a clear fill and no stroke");
}

/// A knot the boolean leaves alone keeps the flag it had: a corner whose handles happen to be collinear
/// stays a corner, a smooth knot stays smooth, and edits that follow the flag behave as before.
#[test]
fn combined_outlines_keep_the_smooth_flag_of_untouched_knots() {
    use crate::shapes::ellipse;
    let mut a = ellipse(0.0, 0.0, 100.0, 60.0);
    // The left knot is a corner with collinear handles.
    a.subpaths[0].knots[3].smooth = false;
    let mut b = ellipse(50.0, 20.0, 100.0, 60.0);
    b.subpaths[0].op = PathOp::Combine;
    a.subpaths.extend(b.subpaths);
    let merged = combine::combined_outlines(&a).expect("combinable");
    let left = merged.subpaths[0].knots.iter().find(|k| k.anchor.x == 0.0).expect("left anchor survives");
    assert!(!left.smooth, "the corner stays a corner");
    let top = merged.subpaths[0].knots.iter().find(|k| k.anchor.x == 50.0 && k.anchor.y == 0.0).expect("top anchor survives");
    assert!(top.smooth, "the smooth knot stays smooth");
}

/// A knot flagged smooth whose handles are slightly off line reads as a corner to the boolean, but no
/// crossing touches it: it keeps its flag.
#[test]
fn combined_outlines_keep_the_flag_of_an_untouched_knot_with_handles_off_line() {
    use crate::shapes::ellipse;
    let mut a = ellipse(0.0, 0.0, 100.0, 60.0);
    // The left knot's handles are vertical: moving the in handle sideways takes it off the line through
    // the anchor and the out handle.
    a.subpaths[0].knots[3].in_ctrl.x += 0.01;
    assert!(a.subpaths[0].knots[3].smooth);
    a.subpaths.extend(ellipse(50.0, 20.0, 100.0, 60.0).subpaths.into_iter().map(|s| s.with_op(PathOp::Combine)));
    let merged = combine::combined_outlines(&a).expect("combinable");
    let left = merged.subpaths[0].knots.iter().find(|k| k.anchor.x == 0.0).expect("left anchor survives");
    assert!(left.smooth, "the untouched knot keeps its flag");
}

/// Knots made by the combination (the crossings) are not looked up in the input.
#[test]
fn combined_rectangles_get_corner_knots() {
    use crate::shapes::rect;
    let mut a = rect(0.0, 0.0, 10.0, 10.0);
    a.subpaths.extend(rect(5.0, 5.0, 10.0, 10.0).subpaths);
    let merged = combine::combined_outlines(&a).expect("combinable");
    assert!(merged.subpaths[0].knots.iter().all(|k| !k.smooth));
}

/// The flag follows a knot whose handle a crossing shortened: the first ellipse's top knot is cut by the
/// second one, and a corner with collinear handles there stays a corner.
#[test]
fn combined_outlines_keep_the_flag_of_a_knot_next_to_a_crossing() {
    use crate::shapes::ellipse;
    let mut a = ellipse(0.0, 0.0, 100.0, 60.0);
    a.subpaths[0].knots[0].smooth = false;
    a.subpaths.extend(ellipse(50.0, 20.0, 100.0, 60.0).subpaths.into_iter().map(|s| s.with_op(PathOp::Combine)));
    let merged = combine::combined_outlines(&a).expect("combinable");
    let top = merged.subpaths[0].knots.iter().find(|k| k.anchor.x == 50.0 && k.anchor.y == 0.0).expect("top anchor survives");
    assert!(!top.smooth, "the corner stays a corner");
}

/// A knot flagged smooth with slightly off-line handles, one of which a crossing cuts short, was not met
/// by the other curve: it keeps its flag.
#[test]
fn combined_outlines_keep_the_flag_of_an_off_line_knot_next_to_a_crossing() {
    use crate::shapes::ellipse;
    let mut a = ellipse(0.0, 0.0, 100.0, 60.0);
    // The top knot's handles are horizontal: moving the in handle up takes it off the line.
    a.subpaths[0].knots[0].in_ctrl.y += 0.01;
    assert!(a.subpaths[0].knots[0].smooth);
    a.subpaths.extend(ellipse(50.0, 20.0, 100.0, 60.0).subpaths.into_iter().map(|s| s.with_op(PathOp::Combine)));
    let merged = combine::combined_outlines(&a).expect("combinable");
    let top = merged.subpaths[0].knots.iter().find(|k| k.anchor.x == 50.0 && k.anchor.y == 0.0).expect("top anchor survives");
    assert!(top.smooth, "the smooth knot stays smooth");
}

/// Where the knots of two components share an anchor, the flag comes from the one whose curves the
/// output knot has, whatever the order of the components.
#[test]
fn combined_outlines_take_the_flag_from_the_knot_whose_curves_stay() {
    use crate::shapes::ellipse;
    use photocraft_doc::Subpath;
    // The triangle lies inside the ellipse and touches it at the ellipse's left anchor, (0, 30).
    let triangle = Subpath::polygon(&[(0.0, 30.0), (30.0, 10.0), (30.0, 50.0)]);
    let oval = ellipse(0.0, 0.0, 100.0, 60.0).subpaths.remove(0);
    for triangle_first in [true, false] {
        let subpaths = if triangle_first { vec![triangle.clone(), oval.clone()] } else { vec![oval.clone(), triangle.clone()] };
        let merged = combine::combined_outlines(&Path::new(subpaths.into_iter().map(|s| s.with_op(PathOp::Combine)).collect())).expect("combinable");
        let left = merged.subpaths[0].knots.iter().find(|k| k.anchor.x == 0.0 && k.anchor.y == 30.0).expect("left anchor survives");
        assert!(left.smooth, "the ellipse's smooth knot stays smooth (triangle first: {triangle_first})");
    }
}

/// A hole winds the other way, which swaps the handles of its knots: the flags still follow the anchors.
#[test]
fn combined_outlines_keep_the_flags_of_a_hole() {
    use crate::shapes::ellipse;
    let mut a = ellipse(0.0, 0.0, 200.0, 120.0);
    let mut hole = ellipse(50.0, 30.0, 100.0, 60.0).subpaths.remove(0).with_op(PathOp::Subtract);
    hole.knots[3].smooth = false;
    // One handle retracted on a smooth knot: the boolean sees a corner there.
    hole.knots[1].out_ctrl = hole.knots[1].anchor;
    a.subpaths.push(hole);
    let merged = combine::combined_outlines(&a).expect("combinable");
    assert_eq!(merged.subpaths.len(), 2);
    let flag = |x: f64, y: f64| merged.subpaths[1].knots.iter().find(|k| k.anchor.x == x && k.anchor.y == y).expect("hole anchor").smooth;
    assert!(!flag(50.0, 60.0), "the corner stays a corner");
    assert!(flag(150.0, 60.0), "the smooth knot with a retracted handle stays smooth");
    assert!(flag(100.0, 30.0));
}

/// A crossing that lands on a smooth anchor joins two curves: it is a corner, whatever the input flag.
#[test]
fn combined_outlines_make_a_crossing_on_a_smooth_anchor_a_corner() {
    use crate::shapes::{ellipse, rect};
    // The ellipse's bottom anchor, (50, 60), is where the rectangle's top edge crosses it.
    let mut a = ellipse(0.0, 0.0, 100.0, 120.0);
    a.subpaths.extend(rect(0.0, 60.0, 100.0, 60.0).subpaths.into_iter().map(|s| s.with_op(PathOp::Intersect)));
    let merged = combine::combined_outlines(&a).expect("combinable");
    let left = merged.subpaths[0].knots.iter().find(|k| k.anchor.x == 0.0 && k.anchor.y == 60.0).expect("left anchor");
    assert!(!left.smooth, "a smooth anchor cut by the rectangle's edge is a corner");
}
