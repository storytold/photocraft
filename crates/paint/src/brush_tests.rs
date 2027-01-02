//! Brush-engine tests: tips, spacing, dynamics, masks, smoothing, determinism, formats.

use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use photocraft_geom::{Point, Rect};
use photocraft_raster::Surface;

use crate::brush::*;
use crate::dynamics::{Smoother, smooth_points};
use crate::render::{BrushContext, StrokeRenderer, mask_combine, render_stroke, texture_combine};
use crate::tile::GrayTile;
use crate::{Dab, Stroke, StrokePoint, dabs};

fn brush() -> BrushSettings {
    BrushSettings { pressure_size: false, spacing: 0.25, ..Default::default() }
}

fn line(x0: f64, x1: f64, y: f64) -> Vec<StrokePoint> {
    vec![StrokePoint::new(x0, y, 1.0), StrokePoint::new(x1, y, 1.0)]
}

fn dabs_of(b: &BrushSettings, pts: &[StrokePoint]) -> Vec<Dab> {
    dabs(&Stroke { brush: b.clone(), points: pts.to_vec() })
}

fn raster(b: &BrushSettings, d: &Dab) -> (Rect, Vec<f32>) {
    let ctx = BrushContext::new(b);
    let r = ctx.dab_rect(d, false);
    let mut v = Vec::new();
    ctx.rasterize(d, false, r, &mut v);
    (r, v)
}

fn at(r: &(Rect, Vec<f32>), x: i32, y: i32) -> f32 {
    r.1[((y - r.0.y0) * r.0.width() as i32 + (x - r.0.x0)) as usize]
}

fn paint(b: &BrushSettings, pts: &[StrokePoint], w: i32, h: i32) -> Surface {
    let mut s = Surface::new(PixelFormat::RGBA32F);
    let _ = w + h;
    render_stroke(&mut s, b, pts, None, false, 1.0);
    s
}

fn alpha_sum(s: &Surface, r: Rect) -> f32 {
    let mut t = 0.0;
    for y in r.y0..r.y1 {
        for x in r.x0..r.x1 {
            t += s.rgba(x, y)[3];
        }
    }
    t
}

// ---------- tips ----------

#[test]
fn round_tip_roundness_and_angle() {
    let b = brush();
    let mut d = Dab::round(Point::new(50.0, 50.0), 20.0, 1.0);
    d.roundness = 0.25;
    let r = raster(&b, &d);
    // Wide along x, thin along y.
    assert!(at(&r, 50 + 15, 50) > 0.99);
    assert!(at(&r, 50, 50 + 8) < 0.01);
    assert!(at(&r, 50, 50 + 3) > 0.99);
    // Rotated 90° counter-clockwise: now tall.
    d.angle = std::f32::consts::FRAC_PI_2;
    let r = raster(&b, &d);
    assert!(at(&r, 50, 50 - 15) > 0.99);
    assert!(at(&r, 50 + 8, 50) < 0.01);
    // 45°: the long axis runs up-right (y-down image space: x+, y−).
    d.angle = std::f32::consts::FRAC_PI_4;
    let r = raster(&b, &d);
    assert!(at(&r, 60, 40) > 0.99, "{}", at(&r, 60, 40));
    assert!(at(&r, 60, 60) < 0.01);
}

#[test]
fn hardness_profile_is_monotonic() {
    for h in [0.0f32, 0.5, 1.0] {
        let b = BrushSettings { hardness: h, ..brush() };
        let r = raster(&b, &Dab::round(Point::new(50.0, 50.0), 20.0, 1.0));
        // A soft tip paints past its 20 px radius, as Photoshop's does, out to its reach.
        let n = crate::tip_reach(20.0, h).ceil() as i32 + 1;
        let prof: Vec<f32> = (0..n).map(|i| at(&r, 50 + i, 50)).collect();
        assert!(prof.windows(2).all(|w| w[1] <= w[0] + 1e-6), "h={h} {prof:?}");
        assert!(prof[0] > 0.99);
        assert!(*prof.last().unwrap() < 0.002, "h={h} {prof:?}");
        let mid = at(&r, 60, 50);
        if h == 1.0 {
            assert!(mid > 0.99);
        } else if h == 0.0 {
            assert!(mid > 0.2 && mid < 0.8, "{mid}");
        }
    }
}

#[test]
fn hard_edge_is_sharp() {
    // A hardness of 1 is a steep rim: fully opaque inside the nominal radius, empty just past
    // it, with only the anti-aliasing band in between.
    let b = BrushSettings { hardness: 1.0, ..brush() };
    let r = raster(&b, &Dab::round(Point::new(50.0, 50.0), 20.0, 1.0));
    let prof: Vec<f32> = (0..22).map(|i| at(&r, 50 + i, 50)).collect();
    let band = prof.iter().filter(|&&a| (0.01..0.99).contains(&a)).count();
    assert!(band <= 3, "hardness 1 rim is {band} px wide: {prof:?}");
    assert!(prof[17] > 0.99, "translucent inside the rim: {prof:?}");
    assert!(*prof.last().unwrap() < 0.01, "{prof:?}");
    // A soft tip spreads the same crossing over many pixels instead.
    let soft = BrushSettings { hardness: 0.0, ..brush() };
    let rs = raster(&soft, &Dab::round(Point::new(50.0, 50.0), 20.0, 1.0));
    let profs: Vec<f32> = (0..22).map(|i| at(&rs, 50 + i, 50)).collect();
    let soft_band = profs.iter().filter(|&&a| (0.01..0.99).contains(&a)).count();
    assert!(soft_band >= 10, "soft rim is only {soft_band} px: {profs:?}");
}

#[test]
fn sampled_tip_is_scaled_and_oriented() {
    // Tip: left half painted.
    let tip = GrayTile::from_fn(16, 16, |x, _| if x < 8 { 1.0 } else { 0.0 });
    let b = BrushSettings { tip: TipShape::Sampled(tip).into(), ..brush() };
    let d = Dab::round(Point::new(50.0, 50.0), 20.0, 1.0);
    let r = raster(&b, &d);
    assert!(at(&r, 40, 50) > 0.99 && at(&r, 60, 50) < 0.01);
    // Flip X mirrors it.
    let r = raster(&b, &Dab { flip_x: true, ..d });
    assert!(at(&r, 40, 50) < 0.01 && at(&r, 60, 50) > 0.99);
    // Rotated 90° CCW: the painted (left) half moves to the bottom.
    let r = raster(&b, &Dab { angle: std::f32::consts::FRAC_PI_2, ..d });
    assert!(at(&r, 50, 60) > 0.99 && at(&r, 50, 40) < 0.01);
    // Heavily downscaled uses mips: still sensible coverage.
    let r = raster(&b, &Dab::round(Point::new(50.0, 50.0), 2.0, 1.0));
    assert!(r.1.iter().sum::<f32>() > 1.0);
}

#[test]
fn pencil_is_aliased() {
    let b = BrushSettings { aliased: true, hardness: 0.0, size: 9.0, ..brush() };
    let s = paint(&b, &line(10.0, 50.0, 20.5), 64, 40);
    for y in 10..32 {
        for x in 0..64 {
            let a = s.rgba(x, y)[3];
            assert!(a == 0.0 || a == 1.0, "({x},{y}) = {a}");
        }
    }
    assert_eq!(s.rgba(30, 20)[3], 1.0);
    // Anti-aliased brush has partial pixels.
    let s = paint(&BrushSettings { aliased: false, ..b }, &line(10.0, 50.0, 20.3), 64, 40);
    assert!((10..32).any(|y| (0..64).any(|x| (0.01..0.99).contains(&s.rgba(x, y)[3]))));
}

#[test]
fn pencil_dabs_sit_on_the_pixel_grid() {
    use crate::render::{grid_center, grid_square};
    // Odd sizes centre on the pixel holding the point, even ones on the nearest corner.
    assert_eq!(grid_center(10.0, 5.0, 1.0), (10.5, 5.5));
    assert_eq!(grid_center(10.9, 5.2, 3.0), (10.5, 5.5));
    assert_eq!(grid_center(10.0 - 5e-8, 5.0 - 5e-8, 1.0), (10.5, 5.5));
    assert_eq!(grid_center(10.0 - 2e-7, 5.0 - 2e-7, 1.0), (9.5, 4.5));
    assert_eq!(grid_center(10.4, 5.6, 2.0), (10.0, 6.0));
    assert_eq!(grid_square(10.2, 5.7, 1.0), [10.0, 5.0, 11.0, 6.0]);
    assert_eq!(grid_square(10.2, 5.7, 4.0), [8.0, 4.0, 12.0, 8.0]);
    assert_eq!(grid_square(f64::NAN, 0.0, f32::NAN).len(), 4);
    // A 1 px pencil paints exactly the pixel under each point, even on a pixel corner, with
    // no partial alpha.
    let b = BrushSettings { aliased: true, hardness: 1.0, size: 1.0, ..brush() };
    let s = paint(&b, &[StrokePoint::new(7.0, 4.0, 1.0)], 16, 16);
    for y in 0..16 {
        for x in 0..16 {
            assert_eq!(s.rgba(x, y)[3], if (x, y) == (7, 4) { 1.0 } else { 0.0 }, "({x},{y})");
        }
    }
    // A horizontal 1 px line is one pixel thick and unbroken.
    let s = paint(&b, &line(2.0, 20.0, 9.3), 24, 16);
    for x in 2..20 {
        assert_eq!(s.rgba(x, 9)[3], 1.0, "x {x}");
        assert_eq!(s.rgba(x, 8)[3] + s.rgba(x, 10)[3], 0.0, "x {x}");
    }
    // A 4 px dab stays inside its cursor square. In 8 bit: a 32-bit target paints a smaller
    // aliased tip, nothing at 4 px (#17560).
    let b = BrushSettings { size: 4.0, ..b };
    let mut s = Surface::new(PixelFormat::RGBA8);
    render_stroke(&mut s, &b, &[StrokePoint::new(10.2, 5.7, 1.0)], None, false, 1.0);
    let [x0, y0, x1, y1] = grid_square(10.2, 5.7, 4.0);
    for y in 0..16 {
        for x in 0..24 {
            let inside = (x as f64) >= x0 && (x as f64) < x1 && (y as f64) >= y0 && (y as f64) < y1;
            assert!(inside || s.rgba(x, y)[3] == 0.0, "({x},{y}) outside the square is painted");
        }
    }
    assert_eq!(s.rgba(9, 5)[3], 1.0);
}

#[test]
fn pencil_1px_line_is_a_clean_8_connected_staircase() {
    // #2139: a 1 px Pencil line is one pixel per column (or row, when steep) on the line: no
    // doubled pixels at the steps.
    let b = BrushSettings { aliased: true, hardness: 1.0, size: 1.0, ..brush() };
    let cases = [((2.5, 2.5), (22.5, 9.5)), ((3.5, 30.5), (10.5, 5.5)), ((1.2, 1.7), (25.8, 4.1)), ((5.5, 5.5), (17.5, 17.5)), ((20.3, 3.6), (4.9, 12.2))];
    for ((ax, ay), (bx, by)) in cases {
        let s = paint(&b, &[StrokePoint::new(ax, ay, 1.0), StrokePoint::new(bx, by, 1.0)], 40, 40);
        let painted: Vec<(i32, i32)> = (0..40).flat_map(|y| (0..40).map(move |x| (x, y))).filter(|&(x, y)| s.rgba(x, y)[3] > 0.0).collect();
        let (a, e) = ((ax.floor(), ay.floor()), (bx.floor(), by.floor()));
        let steep = (by - ay).abs() > (bx - ax).abs();
        let major = |p: (f64, f64)| if steep { (p.1, p.0) } else { (p.0, p.1) };
        let ((m0, _), (m1, _)) = (major(a), major(e));
        let ((am, an), (bm, bn)) = (major((ax, ay)), major((bx, by)));
        assert_eq!(painted.len() as f64, (m1 - m0).abs() + 1.0, "{a:?}->{e:?}: one pixel per step, got {painted:?}");
        for &(x, y) in &painted {
            if (f64::from(x), f64::from(y)) == a {
                continue; // The pixel the stroke starts in.
            }
            // The pixel's centre is within half a pixel of the line where it crosses its column.
            let (m, n) = major((f64::from(x) + 0.5, f64::from(y) + 0.5));
            let on_line = an + (bn - an) * (m - am) / (bm - am);
            assert!((n - on_line).abs() <= 0.5 + 1e-9, "{a:?}->{e:?}: ({x},{y}) is off the line");
        }
        let columns: std::collections::BTreeSet<i64> = painted.iter().map(|&(x, y)| major((f64::from(x), f64::from(y))).0 as i64).collect();
        assert_eq!(columns.len(), painted.len(), "{a:?}->{e:?}: a column holds two pixels");
    }
}

#[test]
fn pencil_1px_line_is_the_same_whichever_way_and_however_smoothed() {
    // #6336: a ⇧-click line between pixel centres painted different pixels depending on which end
    // it started from, and Smoothing (which splits it into pieces along the line) bent it.
    let pixels = |a: (f64, f64), e: (f64, f64), amount: f32| {
        let mut b = BrushSettings { aliased: true, hardness: 1.0, size: 1.0, ..brush() };
        b.smoothing.amount = amount;
        b.smoothing.catch_up_on_end = true;
        let s = paint(&b, &[StrokePoint::new(a.0, a.1, 1.0), StrokePoint::new(e.0, e.1, 1.0)], 24, 24);
        (0..24).flat_map(|y| (0..24).map(move |x| (x, y))).filter(|&(x, y)| s.rgba(x, y)[3] > 0.0).collect::<Vec<_>>()
    };
    for (a, e) in [((3.5, 3.5), (4.5, 5.5)), ((3.5, 3.5), (8.5, 5.5)), ((2.5, 20.5), (9.5, 17.5)), ((1.5, 1.5), (20.5, 9.5))] {
        let line = pixels(a, e, 0.0);
        assert_eq!(line, pixels(e, a, 0.0), "{a:?}->{e:?} differs from {e:?}->{a:?}");
        for amount in [0.1, 0.5, 0.9] {
            assert_eq!(pixels(a, e, amount), line, "{a:?}->{e:?} at Smoothing {amount}");
            assert_eq!(pixels(e, a, amount), line, "{e:?}->{a:?} at Smoothing {amount}");
        }
    }
    // One right and two down: three pixels, one per row.
    assert_eq!(pixels((3.5, 3.5), (4.5, 5.5), 0.1), vec![(3, 3), (4, 4), (4, 5)]);
    // A straight line fed as many pointer samples along it paints the line's pixels.
    let b = BrushSettings { aliased: true, hardness: 1.0, size: 1.0, ..brush() };
    let samples: Vec<StrokePoint> = (0..=37).map(|i| StrokePoint::new(1.5 + 19.0 * f64::from(i) / 37.0, 1.5 + 8.0 * f64::from(i) / 37.0, 1.0)).collect();
    let s = paint(&b, &samples, 24, 24);
    let sampled: Vec<(i32, i32)> = (0..24).flat_map(|y| (0..24).map(move |x| (x, y))).filter(|&(x, y)| s.rgba(x, y)[3] > 0.0).collect();
    assert_eq!(sampled, pixels((1.5, 1.5), (20.5, 9.5), 0.0));
}

#[test]
fn pencil_1px_freehand_line_never_breaks_where_it_turns() {
    // #8040: each segment of a freehand stroke samples its own line, so where the stroke turned
    // the last pixel of one segment and the first of the next could sit two pixels apart.
    let b = BrushSettings { aliased: true, hardness: 1.0, size: 1.0, ..brush() };
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    for _ in 0..300 {
        let mut pts = vec![StrokePoint::new(20.0 + rnd() * 8.0, 20.0 + rnd() * 8.0, 1.0)];
        for _ in 0..6 {
            let l = *pts.last().unwrap();
            let (dx, dy) = ((rnd() - 0.5) * 6.0, (rnd() - 0.5) * 6.0);
            pts.push(StrokePoint::new((l.x + dx).clamp(1.0, 46.0), (l.y + dy).clamp(1.0, 46.0), 1.0));
        }
        let s = paint(&b, &pts, 48, 48);
        let painted: Vec<(i32, i32)> = (0..48).flat_map(|y| (0..48).map(move |x| (x, y))).filter(|&(x, y)| s.rgba(x, y)[3] > 0.0).collect();
        // Every painted pixel is reachable from the first through 8-connected neighbours.
        let mut reached = vec![painted[0]];
        let mut i = 0;
        while i < reached.len() {
            let (x, y) = reached[i];
            for &q in &painted {
                if (q.0 - x).abs() <= 1 && (q.1 - y).abs() <= 1 && !reached.contains(&q) {
                    reached.push(q);
                }
            }
            i += 1;
        }
        let path: Vec<(f64, f64)> = pts.iter().map(|p| (p.x, p.y)).collect();
        assert_eq!(reached.len(), painted.len(), "the line breaks along {path:?}");
    }
}

#[test]
fn pencil_1px_curve_has_no_holes() {
    // #9003: a curve drawn with the 1 px Pencil broke where it bent. Each segment steps from its
    // own column, so a pixel could be skipped between the end of one segment and the next.
    let b = BrushSettings { aliased: true, hardness: 1.0, size: 1.0, ..brush() };
    let curves: [Vec<StrokePoint>; 3] = [
        (0..70).map(|i| StrokePoint::new(6.0 + 0.75 * f64::from(i), 24.0 + 13.0 * (f64::from(i) / 7.0).sin(), 1.0)).collect(),
        (0..60).map(|i| StrokePoint::new(30.0 + 20.0 * (f64::from(i) / 9.5).cos(), 24.0 + 14.0 * (f64::from(i) / 9.5).sin(), 1.0)).collect(),
        vec![
            StrokePoint::new(4.3, 30.6, 1.0),
            StrokePoint::new(9.8, 8.2, 1.0),
            StrokePoint::new(15.1, 30.9, 1.0),
            StrokePoint::new(27.6, 12.4, 1.0),
            StrokePoint::new(33.2, 31.7, 1.0),
        ],
    ];
    for (k, pts) in curves.iter().enumerate() {
        let s = paint(&b, pts, 64, 48);
        let painted: std::collections::BTreeSet<(i32, i32)> =
            (0..48).flat_map(|y| (0..64).map(move |x| (x, y))).filter(|&(x, y)| s.rgba(x, y)[3] > 0.0).collect();
        let Some(&start) = painted.iter().next() else { panic!("curve {k}: nothing painted") };
        let mut seen = std::collections::BTreeSet::from([start]);
        let mut todo = vec![start];
        while let Some((x, y)) = todo.pop() {
            for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                let q = (x + dx, y + dy);
                if painted.contains(&q) && seen.insert(q) {
                    todo.push(q);
                }
            }
        }
        let holes: Vec<_> = painted.difference(&seen).collect();
        assert!(holes.is_empty(), "curve {k}: the stroke breaks before {holes:?}");
    }
}

// ---------- spacing ----------

#[test]
fn spacing_sets_dab_count() {
    for (spacing, len, expect) in [(0.25f32, 100.0, 21usize), (1.0, 100.0, 6), (0.5, 200.0, 21)] {
        let b = BrushSettings { spacing, size: 20.0, ..brush() };
        assert_eq!(dabs_of(&b, &line(0.0, len, 0.0)).len(), expect, "spacing {spacing}");
    }
    // Spacing carries across segments: a polyline gives the same count as the straight line.
    let b = BrushSettings { spacing: 0.5, size: 20.0, ..brush() };
    let pts: Vec<StrokePoint> = (0..=20).map(|i| StrokePoint::new(i as f64 * 10.0, 0.0, 1.0)).collect();
    assert_eq!(dabs_of(&b, &pts).len(), 21);
    let d = dabs_of(&b, &pts);
    assert!(d.windows(2).all(|w| ((w[1].center.x - w[0].center.x) - 10.0).abs() < 1e-6));
}

#[test]
fn stroke_has_no_seams() {
    // Overlapping dabs must fuse into one solid band: a seam is a periodic gap or a darker
    // join, so the minimum coverage inside the stroke stays at the opacity.
    for spacing in [0.1f32, 0.25, 0.5] {
        let b = BrushSettings { spacing, size: 20.0, ..brush() };
        let s = paint(&b, &line(20.0, 180.0, 100.5), 200, 200);
        for y in 98..=102 {
            for x in 40..=160 {
                let a = s.rgba(x, y)[3];
                assert!(a > 0.99, "spacing {spacing} seam at ({x},{y}): {a}");
            }
        }
    }
}

#[test]
fn hard_round_presets_have_smooth_large_stroke_outlines() {
    // #8842: the centre can be solid while widely spaced discs scallop the outline.
    // Measure the rendered 50% edge of a 150 px stroke, including its sub-pixel position.
    for preset in crate::presets::builtin().into_iter().filter(|p| p.name.starts_with("Hard Round")) {
        for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
            for smoothing in [0.0, 0.49] {
                let mut b = preset.brush.clone();
                b.size = 150.0;
                b.smoothing.amount = smoothing;
                b.smoothing.catch_up_on_end = true;
                let mut s = Surface::new(fmt);
                render_stroke(&mut s, &b, &line(100.0, 800.0, 120.0), None, false, 1.0);
                let (mut min, mut max) = (f32::INFINITY, f32::NEG_INFINITY);
                for x in 220..680 {
                    let edge = (0..120)
                        .find_map(|y| {
                            let (a, next) = (s.rgba(x, y)[3], s.rgba(x, y + 1)[3]);
                            (a <= 0.5 && next > 0.5).then(|| y as f32 + (0.5 - a) / (next - a))
                        })
                        .expect("a full-pressure stroke has a half-coverage edge");
                    min = min.min(edge);
                    max = max.max(edge);
                }
                assert!(max - min < 0.25, "{} {fmt:?} smoothing {smoothing}: scalloped edge spans {} px", preset.name, max - min);
            }
        }
    }
}

#[test]
fn hard_round_presets_have_continuous_pressure_opacity_tapers() {
    // #8842 also shows nested disc boundaries when pressure controls opacity and size.
    // A smooth input ramp must not turn into several-percent steps between adjacent pixels.
    let points: Vec<_> =
        (0..=100).map(|i| StrokePoint { time: i as f64 * 8.0, ..StrokePoint::new(100.0 + i as f64 * 7.0, 120.0, 0.95 - i as f32 * 0.009) }).collect();
    for preset in crate::presets::builtin().into_iter().filter(|p| p.name.starts_with("Hard Round")) {
        for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
            for smoothing in [0.0, 0.49] {
                let mut b = preset.brush.clone();
                b.size = 150.0;
                b.pressure_opacity = true;
                b.smoothing.amount = smoothing;
                // The measured lag (#11888) leaves a 49 % stroke ~150 px short of the pointer, so
                // its end cap would fall inside the span checked below; catch-up on end paints it
                // through to the last point.
                b.smoothing.catch_up_on_end = true;
                let mut s = Surface::new(fmt);
                render_stroke(&mut s, &b, &points, None, false, 1.0);
                assert!(s.rgba(200, 120)[3] > 0.7 && s.rgba(699, 120)[3] < 0.3, "{}: the stroke must still taper", preset.name);
                let max_jump = (200..699).map(|x| (s.rgba(x + 1, 120)[3] - s.rgba(x, 120)[3]).abs()).fold(0.0f32, f32::max);
                assert!(max_jump < 0.02, "{} {fmt:?} smoothing {smoothing}: opacity jumps by {max_jump}", preset.name);
            }
        }
    }
}

// ---------- dynamics ----------

#[test]
fn pressure_controls_size_with_minimum() {
    let b = BrushSettings {
        size: 40.0,
        shape_dynamics: ShapeDynamics {
            enabled: true,
            size: Dynamic { control: Control::PenPressure, minimum: 0.25, ..Default::default() },
            ..Default::default()
        },
        ..brush()
    };
    let pts = vec![StrokePoint::new(0.0, 0.0, 0.0), StrokePoint::new(200.0, 0.0, 1.0)];
    let d = dabs_of(&b, &pts);
    assert!((d[0].radius - 5.0).abs() < 1e-3, "min diameter 25 % of 40 → r 5, got {}", d[0].radius);
    assert!((d.last().unwrap().radius - 20.0).abs() < 0.5);
    assert!(d.windows(2).all(|w| w[1].radius >= w[0].radius - 1e-4));
}

#[test]
fn each_dynamic_responds_through_its_own_curve() {
    // A hard size curve (half pressure gives a fifth of the size range) and a linear opacity.
    let curve = crate::ResponseCurve::new(&[[0.0, 0.0], [0.5, 0.2], [1.0, 1.0]]);
    let b = BrushSettings {
        size: 40.0,
        shape_dynamics: ShapeDynamics { enabled: true, size: Dynamic { curve, ..Dynamic::controlled(Control::PenPressure) }, ..Default::default() },
        transfer: Transfer { enabled: true, opacity: Dynamic::controlled(Control::PenPressure), ..Default::default() },
        ..brush()
    };
    let d = dabs_of(&b, &[StrokePoint::new(0.0, 0.0, 0.5), StrokePoint::new(1.0, 0.0, 0.5)]);
    assert!((d[0].radius - 4.0).abs() < 1e-3, "20 % of a 40 px diameter → r 4, got {}", d[0].radius);
    assert!((d[0].opacity - 0.5).abs() < 1e-3, "opacity keeps its linear response: {}", d[0].opacity);
    // The curve is part of the brush's JSON.
    let json = serde_json::to_value(&b).unwrap();
    let stored: Vec<[f32; 2]> = serde_json::from_value(json["shapeDynamics"]["size"]["curve"].clone()).unwrap();
    assert_eq!(stored, vec![[0.0, 0.0], [0.5, 0.2], [1.0, 1.0]]);
    assert_eq!(json["transfer"]["opacity"]["curve"], serde_json::json!([[0.0, 0.0], [1.0, 1.0]]));
    let back: BrushSettings = serde_json::from_value(json).unwrap();
    assert_eq!(back.shape_dynamics.size.curve, curve);
}

#[test]
fn fade_ramps_over_steps() {
    let b = BrushSettings {
        size: 20.0,
        spacing: 0.5,
        shape_dynamics: ShapeDynamics {
            enabled: true,
            size: Dynamic { control: Control::Fade, fade_steps: 10, minimum: 0.0, ..Default::default() },
            ..Default::default()
        },
        ..brush()
    };
    let d = dabs_of(&b, &line(0.0, 300.0, 0.0));
    assert!((d[0].radius - 10.0).abs() < 1e-3);
    assert!(d[5].radius < d[0].radius * 0.6, "{}", d[5].radius);
    assert!(d.iter().skip(10).all(|x| x.radius <= 0.5 + 1e-6));
    // Fade on opacity (Transfer).
    let b = BrushSettings {
        transfer: Transfer { enabled: true, opacity: Dynamic { control: Control::Fade, fade_steps: 4, ..Default::default() }, ..Default::default() },
        ..brush()
    };
    let d = dabs_of(&b, &line(0.0, 100.0, 0.0));
    assert_eq!(d[0].opacity, 1.0);
    assert_eq!(d[4].opacity, 0.0);
}

#[test]
fn tilt_direction_and_rotation_drive_angle() {
    let mk = |c: Control| BrushSettings { shape_dynamics: ShapeDynamics { enabled: true, angle: Dynamic::controlled(c), ..Default::default() }, ..brush() };
    let mut p = StrokePoint::new(0.0, 0.0, 1.0);
    p.tilt_x = 0.0;
    p.tilt_y = -45.0; // pen leaning "up" the screen
    let pts = vec![p, StrokePoint { x: 50.0, ..p }];
    let d = dabs_of(&mk(Control::PenTilt), &pts);
    assert!((d[0].angle.to_degrees() - 180.0).abs() < 1e-3, "{}", d[0].angle.to_degrees());
    // Direction: travelling down the screen = -90° (counter-clockwise positive).
    let pts = vec![StrokePoint::new(0.0, 0.0, 1.0), StrokePoint::new(0.0, 50.0, 1.0)];
    let d = dabs_of(&mk(Control::Direction), &pts);
    assert!(d.iter().all(|x| (x.angle.to_degrees() + 90.0).abs() < 1e-3));
    // Rotation.
    let mut q = StrokePoint::new(0.0, 0.0, 1.0);
    q.rotation = 30.0;
    let d = dabs_of(&mk(Control::Rotation), &[q, StrokePoint { x: 20.0, ..q }]);
    assert!((d[0].angle.to_degrees() - 30.0).abs() < 1e-3);
    // At full pressure, without Tilt Scale an upright pen, a leaning one,
    // a flat one and a mouse all paint the full size, whatever the minimum (#16714).
    let b = BrushSettings {
        shape_dynamics: ShapeDynamics { enabled: true, size: Dynamic::controlled(Control::PenTilt), ..Default::default() },
        size: 20.0,
        ..brush()
    };
    for tilt_x in [0.0, 45.0, 90.0] {
        let d = dabs_of(&b, &[StrokePoint { tilt_x, ..StrokePoint::new(0.0, 0.0, 1.0) }])[0];
        assert!((d.radius - 10.0).abs() < 1e-3 && d.height == 1.0, "tilt {tilt_x}: {} × {}", d.radius, d.height);
    }
    assert!((dabs_of(&b, &[StrokePoint::without_pressure(0.0, 0.0)])[0].radius - 10.0).abs() < 1e-3);
}

/// #35266: Smoothing repeats the press point before the brush moves on. The first dab waits for the direction instead
/// of being laid unturned across the stroke; a click has none and keeps the tip's own angle.
#[test]
fn the_first_dab_of_a_smoothed_stroke_follows_its_direction() {
    let at = |y: f64, time: f64| StrokePoint { time, ..StrokePoint::new(0.0, y, 1.0) };
    for control in [Control::Direction, Control::InitialDirection] {
        let b = BrushSettings {
            shape_dynamics: ShapeDynamics { enabled: true, angle: Dynamic::controlled(control), ..Default::default() },
            smoothing: Smoothing { enabled: true, amount: 0.1, ..Default::default() },
            ..brush()
        };
        // Held for a moment, then down the screen.
        let d = dabs_of(&b, &[at(0.0, 0.0), at(0.0, 30.0), at(10.0, 60.0), at(30.0, 90.0), at(60.0, 120.0)]);
        assert!(d.len() > 1 && d[0].center.y == 0.0, "the stroke starts at the press");
        assert!(d.iter().all(|x| (x.angle.to_degrees() + 90.0).abs() < 1e-3), "{control:?}: {:?}", d.iter().map(|x| x.angle.to_degrees()).collect::<Vec<_>>());
        let click = dabs_of(&b, &[at(0.0, 0.0), at(0.0, 30.0)]);
        assert_eq!((click.len(), click[0].angle), (1, 0.0));
    }
}

#[test]
fn jitter_is_deterministic_per_seed() {
    let b = BrushSettings {
        size: 30.0,
        seed: 42,
        shape_dynamics: ShapeDynamics {
            enabled: true,
            size: Dynamic::jitter(1.0),
            angle: Dynamic::jitter(1.0),
            roundness: Dynamic { jitter: 1.0, minimum: 0.2, ..Default::default() },
            flip_x_jitter: true,
            flip_y_jitter: true,
            ..Default::default()
        },
        scattering: Scattering { enabled: true, scatter: Dynamic::jitter(2.0), both_axes: true, count: 3, count_jitter: Dynamic::jitter(1.0) },
        ..brush()
    };
    let pts = line(0.0, 300.0, 50.0);
    let a = dabs_of(&b, &pts);
    assert_eq!(a, dabs_of(&b, &pts));
    let c = dabs_of(&BrushSettings { seed: 43, ..b.clone() }, &pts);
    assert_ne!(a, c);
    // Jitter actually varies things, within their ranges.
    let radii: Vec<f32> = a.iter().map(|d| d.radius).collect();
    assert!(radii.iter().any(|&r| r < 10.0) && radii.iter().all(|&r| r <= 15.0 + 1e-4));
    assert!(a.iter().all(|d| d.roundness >= 0.2 - 1e-6 && d.roundness <= 1.0));
    assert!(a.iter().any(|d| d.flip_x) && a.iter().any(|d| !d.flip_x));
    // Chunked feeding gives identical dabs.
    let mut r = StrokeRenderer::new(&b, None, 1.0).record_dabs();
    let many: Vec<StrokePoint> = (0..=30).map(|i| StrokePoint::new(i as f64 * 10.0, 50.0, 1.0)).collect();
    for ch in many.chunks(4) {
        r.push(ch);
    }
    r.finish();
    assert_eq!(r.dabs(), dabs_of(&b, &many).as_slice());
}

#[test]
fn scattering_stays_in_bounds() {
    for both in [false, true] {
        let b = BrushSettings {
            size: 20.0,
            scattering: Scattering { enabled: true, scatter: Dynamic::jitter(2.0), both_axes: both, count: 4, ..Default::default() },
            ..brush()
        };
        let d = dabs_of(&b, &line(0.0, 400.0, 100.0));
        // count 4 per spacing step (5 px) → 81 steps.
        assert_eq!(d.len(), 81 * 4);
        let max_off = 2.0 * 10.0;
        assert!(d.iter().all(|x| (x.center.y - 100.0).abs() <= max_off + 1e-6));
        assert!(d.iter().any(|x| (x.center.y - 100.0).abs() > max_off * 0.5), "scatter too small");
        if !both {
            // Perpendicular only: x stays on the spacing grid.
            assert!(d.iter().all(|x| (x.center.x / 5.0 - (x.center.x / 5.0).round()).abs() < 1e-6));
        } else {
            assert!(d.iter().any(|x| (x.center.x / 5.0 - (x.center.x / 5.0).round()).abs() > 0.1));
        }
    }
}

#[test]
fn zero_scatter_keeps_dabs_on_the_stroke() {
    // Scatter at 0 % must not move a dab, even with the section switched on.
    let on = BrushSettings { scattering: Scattering { enabled: true, ..Default::default() }, ..brush() };
    for b in [brush(), on] {
        let d = dabs_of(&b, &line(10.0, 90.0, 40.5));
        assert!(d.len() > 4);
        assert!(
            d.iter().all(|x| (x.center.y - 40.5).abs() < 1e-9),
            "scatter moved dabs off the stroke: {:?}",
            d.iter().map(|x| x.center.y).collect::<Vec<_>>()
        );
    }
}

#[test]
fn color_dynamics_ranges() {
    let base = BrushSettings { color: [1.0, 0.0, 0.0, 1.0], background: [0.0, 0.0, 1.0, 1.0], seed: 5, ..brush() };
    // FG/BG jitter mixes between the two colours only.
    let b = BrushSettings { color_dynamics: ColorDynamics { enabled: true, fg_bg: Dynamic::jitter(1.0), ..Default::default() }, ..base.clone() };
    let d = dabs_of(&b, &line(0.0, 200.0, 0.0));
    assert!(d.iter().all(|x| x.color[1].abs() < 1e-5 && (x.color[0] + x.color[2] - 1.0).abs() < 1e-3 || x.color[0].max(x.color[2]) >= 0.999));
    assert!(d.iter().any(|x| x.color[2] > 0.5) && d.iter().any(|x| x.color[0] > 0.5));
    // Hue jitter keeps saturation/brightness of a pure colour.
    let b = BrushSettings { color_dynamics: ColorDynamics { enabled: true, hue_jitter: 1.0, ..Default::default() }, ..base.clone() };
    let d = dabs_of(&b, &line(0.0, 200.0, 0.0));
    for x in &d {
        let mx = x.color[0].max(x.color[1]).max(x.color[2]);
        let mn = x.color[0].min(x.color[1]).min(x.color[2]);
        assert!((mx - 1.0).abs() < 1e-4 && mn.abs() < 1e-4, "{:?}", x.color);
    }
    assert!(d.iter().any(|x| x.color[1] > 0.5 || x.color[2] > 0.5));
    // Purity -1 desaturates completely.
    let b = BrushSettings { color_dynamics: ColorDynamics { enabled: true, purity: -1.0, ..Default::default() }, ..base.clone() };
    let d = dabs_of(&b, &line(0.0, 20.0, 0.0));
    assert!(d.iter().all(|x| (x.color[0] - x.color[1]).abs() < 1e-5 && (x.color[1] - x.color[2]).abs() < 1e-5));
    // Per-stroke: one colour for all dabs.
    let b = BrushSettings { color_dynamics: ColorDynamics { enabled: true, per_tip: false, hue_jitter: 1.0, ..Default::default() }, ..base.clone() };
    let d = dabs_of(&b, &line(0.0, 200.0, 0.0));
    assert!(d.windows(2).all(|w| w[0].color == w[1].color));
    // Per-tip colours land in the pixels.
    let b =
        BrushSettings { size: 10.0, spacing: 3.0, color_dynamics: ColorDynamics { enabled: true, fg_bg: Dynamic::jitter(1.0), ..Default::default() }, ..base };
    let s = paint(&b, &line(10.0, 310.0, 20.0), 330, 40);
    let colours: Vec<[f32; 4]> = (0..11).map(|i| s.rgba(10 + i * 30, 20)).collect();
    assert!(colours.iter().any(|c| c[2] > 0.6) && colours.iter().any(|c| c[0] > 0.6), "{colours:?}");
}

#[test]
fn transfer_opacity_caps_and_flow_builds() {
    // Pressure on opacity caps coverage.
    let b =
        BrushSettings { transfer: Transfer { enabled: true, opacity: Dynamic::controlled(Control::PenPressure), ..Default::default() }, size: 10.0, ..brush() };
    let pts = vec![StrokePoint::new(10.0, 10.0, 0.4), StrokePoint::new(90.0, 10.0, 0.4)];
    let s = paint(&b, &pts, 100, 20);
    assert!((s.rgba(50, 10)[3] - 0.4).abs() < 0.01, "{}", s.rgba(50, 10)[3]);
    // Low flow builds up with overlap but never past the opacity.
    let b = BrushSettings { flow: 0.1, opacity: 0.8, size: 10.0, ..brush() };
    let one = paint(&b, &[StrokePoint::new(50.0, 10.0, 1.0)], 100, 20).rgba(50, 10)[3];
    let many = paint(&b, &line(40.0, 60.0, 10.0), 100, 20).rgba(50, 10)[3];
    assert!((one - 0.08).abs() < 0.01, "{one}");
    assert!(many > one * 3.0 && many <= 0.8 + 1e-4, "{many}");
    // Flow jitter varies the dab alpha deterministically.
    let b = BrushSettings { transfer: Transfer { enabled: true, flow: Dynamic::jitter(1.0), ..Default::default() }, ..brush() };
    let d = dabs_of(&b, &line(0.0, 100.0, 0.0));
    assert!(d.iter().any(|x| x.alpha < 0.5) && d.iter().all(|x| x.alpha <= 1.0));
}

#[test]
fn build_up_accumulates_over_time() {
    let b = BrushSettings { build_up: true, build_up_rate: 20.0, flow: 0.05, size: 20.0, hardness: 1.0, ..brush() };
    let hold = |ms: f64| {
        let mut a = StrokePoint::new(50.0, 50.0, 1.0);
        let mut z = a;
        a.time = 0.0;
        z.time = ms;
        let s = paint(&b, &[a, z], 100, 100);
        (dabs_of(&b, &[a, z]).len(), s.rgba(50, 50)[3])
    };
    let (n0, a0) = hold(0.0);
    let (n1, a1) = hold(500.0);
    let (n2, a2) = hold(2000.0);
    // A click lays two dabs with the airbrush on (#11886), then one per 50 ms at this rate.
    assert_eq!((n0, n1, n2), (2, 12, 42));
    assert!(a0 < a1 && a1 < a2, "{a0} {a1} {a2}");
    // Without build-up, lingering adds nothing.
    let nb = BrushSettings { build_up: false, ..b };
    let mut a = StrokePoint::new(50.0, 50.0, 1.0);
    let z = StrokePoint { time: 2000.0, ..a };
    a.time = 0.0;
    assert_eq!(dabs_of(&nb, &[a, z]).len(), 1);
}

#[test]
fn huge_airbrush_time_gap_emits_bounded_catch_up() {
    let b = BrushSettings { build_up: true, build_up_rate: 1000.0, ..brush() };
    let a = StrokePoint { time: 0.0, ..StrokePoint::new(20.0, 20.0, 1.0) };
    let brief_pause = StrokePoint { time: 200.0, ..a };
    assert_eq!(dabs_of(&b, &[a, brief_pause]).len(), 202, "a 200 ms pause should retain its airbrush build-up (after the click's two dabs)");

    let z = StrokePoint { time: f64::MAX, ..a };
    let d = dabs_of(&b, &[a, z]);
    assert!(d.len() <= 3, "a huge pause should resume with one dab, not replay its time backlog: {}", d.len());
    assert_eq!(d.last().map(|dab| dab.center), Some(Point::new(20.0, 20.0)));

    let infinite = StrokePoint { time: f64::INFINITY, ..a };
    assert!(dabs_of(&b, &[a, infinite]).len() <= 2, "the click's two dabs, no backlog");
}

#[test]
fn unbounded_brush_dimensions_are_safe_in_the_public_renderer() {
    let brush = BrushSettings { size: f32::MAX, dual_brush: DualBrush { enabled: true, size: f32::INFINITY, ..Default::default() }, ..brush() };
    let ctx = BrushContext::new(&brush);
    assert_eq!(ctx.brush.size, crate::MAX_BRUSH_SIZE);
    assert_eq!(ctx.brush.dual_brush.size, 0.5);

    let d = dabs_of(&brush, &[StrokePoint::new(10.0, 10.0, 1.0)]);
    assert!(d.iter().all(|dab| dab.radius <= crate::MAX_BRUSH_SIZE / 2.0));
}

#[test]
fn texture_modulates_coverage() {
    let tile = GrayTile::from_fn(8, 8, |x, _| if x < 4 { 1.0 } else { 0.0 });
    let tex = |mode: MaskMode, depth: f32, each_tip: bool| BrushSettings {
        size: 40.0,
        texture: Texture { enabled: true, pattern: Pattern::Tile(tile.clone()), mode, depth, each_tip, ..Default::default() },
        ..brush()
    };
    for each_tip in [false, true] {
        let s = paint(&tex(MaskMode::Multiply, 1.0, each_tip), &line(20.0, 80.0, 30.0), 100, 60);
        assert!(s.rgba(46, 30)[3] < 0.1, "dark texel blocks paint");
        assert!(s.rgba(41, 30)[3] > 0.9, "light texel passes");
        let half = paint(&tex(MaskMode::Multiply, 0.5, each_tip), &line(20.0, 80.0, 30.0), 100, 60);
        let v = half.rgba(46, 30)[3];
        if each_tip {
            // Per-tip texturing builds up across overlapping dabs.
            assert!(v > 0.5 && v < 1.0, "{v}");
        } else {
            assert!((v - 0.5).abs() < 0.02, "{v}");
        }
    }
    // Brightness and invert.
    let mut b = tex(MaskMode::Multiply, 1.0, false);
    b.texture.invert = true;
    let s = paint(&b, &line(20.0, 80.0, 30.0), 100, 60);
    assert!(s.rgba(46, 30)[3] > 0.9 && s.rgba(41, 30)[3] < 0.1);
    b.texture.invert = false;
    b.texture.brightness = 1.0;
    let s = paint(&b, &line(20.0, 80.0, 30.0), 100, 60);
    // +150 lifts a black texel by 150 levels of 255, not to white (#3340).
    let lifted = s.rgba(46, 30)[3];
    assert!((lifted - 150.0 / 255.0).abs() < 0.02, "{lifted}");
    // All modes keep zero coverage at zero and stay in range.
    for m in [
        MaskMode::Multiply,
        MaskMode::Subtract,
        MaskMode::Darken,
        MaskMode::Overlay,
        MaskMode::ColorDodge,
        MaskMode::ColorBurn,
        MaskMode::LinearBurn,
        MaskMode::HardMix,
        MaskMode::LinearHeight,
        MaskMode::Height,
    ] {
        for t in [0.0, 0.3, 1.0] {
            assert_eq!(mask_combine(m, 0.0, t, 1.0), 0.0, "{m:?}");
            let v = mask_combine(m, 0.7, t, 0.8);
            assert!((0.0..=1.0).contains(&v), "{m:?}");
        }
        for t in [0.0, 0.3, 1.0] {
            assert_eq!(texture_combine(m, 0.0, t, 1.0), 0.0, "{m:?}");
            let v = texture_combine(m, 0.7, t, 0.8);
            assert!((0.0..=1.0).contains(&v), "{m:?}");
        }
        assert!((0.0..=1.0).contains(&texture_combine(m, 0.7, f32::NAN, f32::INFINITY)), "{m:?}");
        // Full-white texture never reduces multiply-like masks below the brush.
        assert!(mask_combine(m, 0.6, 1.0, 1.0) >= 0.6 - 1e-5 || matches!(m, MaskMode::Overlay), "{m:?}");
    }
    // Depth jitter per tip is deterministic and within [min depth, depth].
    let mut b = tex(MaskMode::Multiply, 0.8, true);
    b.texture.depth_jitter = Dynamic { jitter: 1.0, minimum: 0.25, ..Default::default() };
    let d = dabs_of(&b, &line(0.0, 200.0, 0.0));
    assert!(d.iter().all(|x| x.depth <= 0.8 + 1e-6 && x.depth >= 0.8 * 0.25 - 1e-6));
    assert!(d.iter().any(|x| x.depth < 0.6));
}

/// Texture Brightness and Contrast as Photoshop applies them, measured by stroking a 0..255 grey
/// ramp pattern in Multiply mode at 100 % depth (the stroke's opacity is then the pattern value):
/// (setting, ramp value, opacity read back), in levels of 255 (#3340).
#[test]
fn texture_brightness_and_contrast_match_photoshop() {
    let level = |brightness: f32, contrast: f32, invert: bool, v: f32| {
        // The model's ranges: brightness ±150 → ±1; contrast -50..0 → -1..0, 0..100 → 0..1.
        let c = if contrast < 0.0 { contrast / 50.0 } else { contrast / 100.0 };
        let t = Texture { brightness: brightness / 150.0, contrast: c, invert, ..Default::default() };
        t.level(v / 255.0) * 255.0
    };
    for (b, c, inv, v, want) in [
        (87.0, 0.0, false, 8.0, 95.0),
        (87.0, 0.0, false, 200.0, 255.0),
        (-87.0, 0.0, false, 104.0, 17.0),
        (150.0, 0.0, false, 8.0, 158.0),
        (0.0, 50.0, false, 104.0, 81.0),
        (0.0, 50.0, false, 136.0, 145.0),
        (0.0, -50.0, false, 8.0, 67.0),
        (0.0, -50.0, false, 248.0, 188.0),
        (0.0, 100.0, false, 120.0, 0.0),
        (0.0, 100.0, false, 136.0, 255.0),
        // Positive contrast after the shift, negative contrast before it.
        (40.0, 50.0, false, 104.0, 161.0),
        (40.0, 50.0, false, 40.0, 33.0),
        (-40.0, -30.0, false, 120.0, 82.0),
        (-40.0, -30.0, false, 248.0, 172.0),
        // Invert comes last.
        (40.0, 0.0, true, 8.0, 207.0),
        (0.0, 50.0, true, 72.0, 238.0),
    ] {
        let got = level(b, c, inv, v);
        assert!((got - want).abs() <= 2.0, "brightness {b}, contrast {c}, invert {inv}, ramp {v}: {got} (Photoshop {want})");
    }
}

/// The Texture modes that differ from the Dual Brush's, against single Photoshop dabs over a
/// 0..255 ramp: (mode, depth, brush coverage, ramp value, opacity read back), in levels of 255.
#[test]
fn texture_modes_match_photoshop() {
    use MaskMode::*;
    for (m, d, v, t, want) in [
        // Height: a low depth paints the dark valleys only, more depth fills the pattern.
        (Height, 0.0, 255.0, 8.0, 0.0),
        (Height, 0.01, 255.0, 8.0, 28.0),
        (Height, 0.05, 255.0, 8.0, 148.0),
        (Height, 0.05, 255.0, 136.0, 20.0),
        (Height, 0.13, 255.0, 8.0, 255.0),
        (Height, 0.13, 255.0, 152.0, 244.0),
        (Height, 0.13, 255.0, 248.0, 148.0),
        (Height, 0.13, 186.0, 88.0, 201.0),
        (Height, 0.13, 142.0, 104.0, 116.0),
        (Height, 0.25, 255.0, 248.0, 255.0),
        // Linear Height: graded by the pattern while the reach stays below its top.
        (LinearHeight, 0.01, 255.0, 152.0, 15.0),
        (LinearHeight, 0.05, 255.0, 8.0, 151.0),
        (LinearHeight, 0.05, 255.0, 152.0, 63.0),
        (LinearHeight, 0.10, 255.0, 72.0, 240.0),
        (LinearHeight, 0.13, 101.0, 120.0, 82.0),
        (LinearHeight, 0.13, 142.0, 104.0, 130.0),
        // Subtract: the light parts take paint away.
        (Subtract, 1.0, 255.0, 8.0, 247.0),
        (Subtract, 1.0, 255.0, 248.0, 7.0),
        (Subtract, 0.5, 224.0, 72.0, 188.0),
        // Color Burn / Color Dodge below full depth.
        (ColorBurn, 0.5, 224.0, 72.0, 207.0),
        (ColorDodge, 0.5, 99.0, 120.0, 130.0),
        // Unchanged modes.
        (Multiply, 0.13, 255.0, 8.0, 223.0),
        (Darken, 0.5, 255.0, 8.0, 131.0),
    ] {
        let got = texture_combine(m, v / 255.0, t / 255.0, d) * 255.0;
        assert!((got - want).abs() <= 3.0, "{m:?} depth {d}, coverage {v}, ramp {t}: {got} (Photoshop {want})");
    }
}

/// #3340: an imported Height-mode brush at a low depth with a darkened pattern painted nothing.
#[test]
fn low_depth_height_texture_paints() {
    let tile = GrayTile::from_fn(8, 8, |x, y| if (x + y) % 2 == 0 { 0.45 } else { 0.6 });
    for mode in [MaskMode::Height, MaskMode::LinearHeight] {
        let b = BrushSettings {
            size: 40.0,
            texture: Texture { enabled: true, pattern: Pattern::Tile(tile.clone()), mode, depth: 0.13, brightness: -87.0 / 150.0, ..Default::default() },
            ..brush()
        };
        let s = paint(&b, &line(20.0, 80.0, 30.0), 100, 60);
        let a = s.rgba(50, 30)[3];
        assert!(a > 0.95, "{mode:?}: {a}");
    }
}

#[test]
fn dual_brush_intersects() {
    // Dual tip: small dabs far apart → the stroke survives only where they land.
    let b = BrushSettings { size: 30.0, dual_brush: DualBrush { enabled: true, size: 6.0, spacing: 5.0, hardness: 1.0, ..Default::default() }, ..brush() };
    let s = paint(&b, &line(20.0, 200.0, 30.0), 220, 60);
    // Dual dabs every 30 px starting at x = 20.
    assert!(s.rgba(20, 30)[3] > 0.9 && s.rgba(50, 30)[3] > 0.9);
    assert!(s.rgba(35, 30)[3] < 0.01, "between dual dabs: {}", s.rgba(35, 30)[3]);
    // Outside the primary (y beyond its radius) nothing, even if dual covers.
    assert_eq!(s.rgba(20, 50)[3], 0.0);
    // Without dual, the stroke is continuous.
    let s = paint(&BrushSettings { dual_brush: DualBrush::default(), ..b }, &line(20.0, 200.0, 30.0), 220, 60);
    assert!(s.rgba(35, 30)[3] > 0.9);
}

#[test]
fn wet_edges_shape_the_stroke_not_each_dab() {
    // #2088: Wet Edges darkens the rim of the whole stroke. Along the centre of a straight stroke
    // of overlapping dabs the paint is even (no chain of per-dab rings), and the stroke's sides are
    // darker than its centre.
    let b = BrushSettings { size: 40.0, hardness: 0.8, wet_edges: true, ..brush() };
    let s = paint(&b, &line(20.0, 220.0, 50.0), 240, 100);
    let centre: Vec<f32> = (60..180).map(|x| s.rgba(x, 50)[3]).collect();
    let (lo, hi) = centre.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &a| (lo.min(a), hi.max(a)));
    assert!(hi - lo < 0.02, "centre line is even: {lo}..{hi}");
    assert!(hi < 0.6, "wet interior is lighter: {hi}");
    for x in [80, 120, 160] {
        // The rim is where the tip's edge falls through half coverage, a pixel or two wide on a hard tip (#17439).
        let side = (60..75).map(|y| s.rgba(x, y)[3]).fold(0.0, f32::max);
        assert!(side > hi + 0.1, "the side at x={x} is darker than the centre: {side} vs {hi}");
    }
}

#[test]
fn wet_edges_and_noise() {
    let b = BrushSettings { size: 40.0, hardness: 0.0, wet_edges: true, ..brush() };
    let s = paint(&b, &line(20.0, 120.0, 50.0), 140, 100);
    let centre = s.rgba(70, 50)[3];
    assert!(centre < 0.6, "wet interior is lighter: {centre}");
    // Overlap doesn't build up past a single dab.
    let single = paint(&b, &[StrokePoint::new(70.0, 50.0, 1.0)], 140, 100).rgba(70, 50)[3];
    assert!((centre - single).abs() < 0.05, "{centre} vs {single}");
    // Rim is darker than the interior for a hard tip, gently as measured (#17316).
    let hb = BrushSettings { hardness: 1.0, ..b };
    let d = paint(&hb, &[StrokePoint::new(50.0, 50.0, 1.0)], 100, 100);
    let rim = (60..75).map(|x| d.rgba(x, 50)[3]).fold(0.0, f32::max);
    assert!(rim > d.rgba(50, 50)[3] + 0.07, "{rim}");
    // Noise: soft coverage gets a light grain, not the old near-binary dither.
    let soft = BrushSettings { size: 40.0, hardness: 0.0, ..brush() };
    let a = paint(&soft, &[StrokePoint::new(50.0, 50.0, 1.0)], 100, 100);
    let n = paint(&BrushSettings { noise: true, ..soft }, &[StrokePoint::new(50.0, 50.0, 1.0)], 100, 100);
    let (mut sum, mut squares, mut count) = (0.0, 0.0, 0usize);
    for y in 30..70 {
        for x in 30..70 {
            let delta = 255.0 * f64::from(a.rgba(x, y)[3] - n.rgba(x, y)[3]);
            sum += delta;
            squares += delta * delta;
            count += 1;
        }
    }
    let mean = sum / count as f64;
    let deviation = (squares / count as f64 - mean * mean).max(0.0).sqrt();
    assert!(mean.abs() <= 2.0, "Noise mean {mean}");
    assert!((10.0..=20.0).contains(&deviation), "Noise std {deviation}");
}

#[test]
fn smoothing_modes() {
    let zig: Vec<StrokePoint> = (0..40).map(|i| StrokePoint::new(i as f64 * 5.0, if i % 2 == 0 { 0.0 } else { 6.0 }, 1.0)).collect();
    let dev = |pts: &[StrokePoint]| pts.iter().map(|p| (p.y - 3.0).abs()).sum::<f64>() / pts.len() as f64;
    // Exponential smoothing reduces the zig-zag.
    let cfg = Smoothing { amount: 0.8, catch_up_on_end: true, ..Default::default() };
    let sm = smooth_points(&cfg, 1.0, &zig);
    assert!(dev(&sm[5..sm.len() - 1]) < dev(&zig) * 0.5);
    // Catch-up on end finishes at the last input point; without it, the stroke ends short.
    assert_eq!(sm.last().map(|p| (p.x, p.y)), zig.last().map(|p| (p.x, p.y)));
    let no = smooth_points(&Smoothing { catch_up_on_end: false, ..cfg.clone() }, 1.0, &zig);
    assert!(no.last().unwrap().x < zig.last().unwrap().x - 1.0);
    // Pulled string: jitter smaller than the string moves nothing; the brush trails by the string.
    let ps = Smoothing { amount: 0.2, pulled_string: true, catch_up_on_end: false, ..Default::default() };
    let jitter: Vec<StrokePoint> = (0..20).map(|i| StrokePoint::new(if i % 2 == 0 { 0.0 } else { 5.0 }, 0.0, 1.0)).collect();
    assert_eq!(smooth_points(&ps, 1.0, &jitter).len(), 1, "within the 60 px string: no motion");
    let far = smooth_points(&ps, 1.0, &[StrokePoint::new(0.0, 0.0, 1.0), StrokePoint::new(100.0, 0.0, 1.0)]);
    assert!((far.last().unwrap().x - 40.0).abs() < 1e-4);
    // Adjust for zoom: at 200 % zoom the string is half as long in image pixels.
    let far = smooth_points(&ps, 2.0, &[StrokePoint::new(0.0, 0.0, 1.0), StrokePoint::new(100.0, 0.0, 1.0)]);
    assert!((far.last().unwrap().x - 70.0).abs() < 1e-4);
    // Stroke catch-up: a pause (timestamps) lets the brush converge on the pointer.
    let mut a = StrokePoint::new(0.0, 0.0, 1.0);
    a.time = 0.0;
    let b = StrokePoint { x: 100.0, time: 16.0, ..a };
    let c = StrokePoint { time: 1000.0, ..b };
    let d = StrokePoint { time: 2000.0, ..b };
    let mut s = Smoother::new(&Smoothing { amount: 0.8, catch_up: true, catch_up_on_end: false, ..Default::default() }, 1.0);
    let mut out = Vec::new();
    for p in [a, b, c, d] {
        s.push(p, &mut out);
    }
    // One catch-up step every 50 ms: after 2 s most of the way there, still easing in (measured
    // at 50 %: 165 px behind at release, 16 px after 2 s, #17732).
    assert!(out.last().unwrap().x > 80.0, "{}", out.last().unwrap().x);
    let mut s = Smoother::new(&Smoothing { amount: 0.8, catch_up: false, catch_up_on_end: false, ..Default::default() }, 1.0);
    let mut out = Vec::new();
    for p in [a, b, c, d] {
        s.push(p, &mut out);
    }
    assert!(out.last().unwrap().x < 70.0, "{}", out.last().unwrap().x);
}

#[test]
fn disabled_smoothing_keeps_its_settings_and_paints_unsmoothed_at_every_depth() {
    let pts = vec![StrokePoint::new(10.0, 20.0, 1.0), StrokePoint::new(30.0, 8.0, 0.5), StrokePoint::new(50.0, 20.0, 0.8)];
    for pulled_string in [false, true] {
        let smoothing = Smoothing { enabled: false, amount: 0.8, pulled_string, catch_up_on_end: true, ..Default::default() };
        let got = smooth_points(&smoothing, 1.0, &pts);
        assert_eq!(got.len(), pts.len());
        for (a, b) in got.iter().zip(&pts) {
            assert_eq!((a.x, a.y, a.pressure), (b.x, b.y, b.pressure));
        }
        let b = BrushSettings { size: 9.0, smoothing: smoothing.clone(), ..brush() };
        let zero = BrushSettings { smoothing: Smoothing { amount: 0.0, ..smoothing.clone() }, ..b.clone() };
        for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
            let (mut off, mut reference) = (Surface::new(fmt), Surface::new(fmt));
            render_stroke(&mut off, &b, &pts, None, false, 1.0);
            render_stroke(&mut reference, &zero, &pts, None, false, 1.0);
            for y in 0..40 {
                for x in 0..64 {
                    assert_eq!(off.pixel(x, y), reference.pixel(x, y), "{fmt:?} at {x},{y}");
                }
            }
        }
        // Disabling is not an amount=0 rewrite: saving and re-enabling recover the same mode.
        let mut back: Smoothing = serde_json::from_value(serde_json::to_value(&smoothing).unwrap()).unwrap();
        assert_eq!(back, smoothing);
        back.enabled = true;
        // Re-enabled, it smooths again: different points, or fewer (a pulled string that hasn't
        // been pulled taut leaves the brush where it started, #11888).
        let again = smooth_points(&back, 1.0, &pts);
        assert!(again.len() != pts.len() || again.iter().zip(&pts).any(|(a, b)| a.x != b.x || a.y != b.y));
    }
    // Existing brush JSON has no switch and must retain its old smoothing behavior.
    let legacy: Smoothing = serde_json::from_str(r#"{"amount":0.8,"pulledString":true}"#).unwrap();
    assert!(legacy.enabled && legacy.amount == 0.8 && legacy.pulled_string);
}

#[test]
fn smoothing_string_runs_from_the_lagging_brush_to_the_pointer() {
    // #3479: the canvas draws the line between the brush and the pointer.
    let cfg = Smoothing { amount: 0.8, catch_up_on_end: true, ..Default::default() };
    let mut s = Smoother::new(&cfg, 1.0);
    let mut out = Vec::new();
    assert_eq!(s.string(), None, "no stroke yet");
    s.push(StrokePoint::new(0.0, 0.0, 1.0), &mut out);
    assert_eq!(s.string(), None, "the first point is the brush");
    s.push(StrokePoint::new(100.0, 0.0, 1.0), &mut out);
    let (brush, pointer) = s.string().unwrap();
    assert!(brush[0] > 0.0 && brush[0] < 100.0, "the brush lags: {brush:?}");
    assert_eq!(pointer, [100.0, 0.0]);
    let mut off = Smoother::new(&Smoothing { amount: 0.0, ..cfg }, 1.0);
    off.push(StrokePoint::new(0.0, 0.0, 1.0), &mut out);
    off.push(StrokePoint::new(100.0, 0.0, 1.0), &mut out);
    assert_eq!(off.string(), None, "smoothing off: no string");
}

#[test]
fn smoothing_steps_once_per_pen_sample_and_merges_fast_mouse_samples() {
    // Measured in the reference application: a pen sample moves the brush the same share of the
    // way whether samples come 8, 16 or 32 ms apart, towards the sample before it. Mouse moves
    // that come faster than it reads them are merged, about one per frame (#17732).
    let cfg = Smoothing { amount: 0.5, catch_up: false, catch_up_on_end: false, ..Default::default() };
    let a = crate::dynamics::smoothing_pull(0.5);
    let run = |interval: f64, pen: bool| {
        let mut s = Smoother::new(&cfg, 1.0);
        let mut out = Vec::new();
        for i in 0..=10 {
            let p = StrokePoint { time: f64::from(i) * interval, ..StrokePoint::new(f64::from(i) * 10.0, 0.0, 1.0) };
            s.push(if pen { p } else { StrokePoint { pressure_present: false, ..p } }, &mut out);
        }
        out.last().map_or(0.0, |p| p.x)
    };
    // Steps towards 0, 10, …, 90 px: the newest sample's step waits for the next report.
    let want: f64 = (1..10).fold(0.0, |x, i| x + (f64::from(i) * 10.0 - x) * a);
    for interval in [8.0, 16.0, 32.0] {
        let got = run(interval, true);
        assert!((got - want).abs() < 1e-9, "pen samples {interval} ms apart: {got}, want {want}");
    }
    assert!((run(16.0, false) - want).abs() < 1e-9, "a mouse at 60 Hz steps once per sample");
    assert!(run(4.0, false) < want - 1.0, "a mouse at 250 Hz is merged, so the brush lags further");
    // Without timestamps each point is one step, as before.
    let mut s = Smoother::new(&cfg, 1.0);
    let mut out = Vec::new();
    for x in [0.0, 100.0] {
        s.push(StrokePoint::new(x, 0.0, 1.0), &mut out);
    }
    assert!((out.last().map_or(0.0, |p| p.x) - 50.0).abs() < 1e-4);
}

#[test]
fn pen_samples_that_share_a_frames_time_each_take_their_step() {
    // The canvas stamps the samples of one frame with the frame's time, and a tablet reports
    // several per frame. The reference application steps per pen sample, so they lag no more
    // than the same samples with times of their own.
    let cfg = Smoothing { amount: 0.25, catch_up: true, catch_up_on_end: false, ..Default::default() };
    let run = |time: &dyn Fn(u32) -> f64| {
        let mut s = Smoother::new(&cfg, 1.0);
        let mut out = Vec::new();
        for i in 0..=12 {
            s.push(StrokePoint { time: time(i), ..StrokePoint::new(f64::from(i) * 10.0, 0.0, 1.0) }, &mut out);
        }
        out.last().map_or(0.0, |p| p.x)
    };
    // After the press: samples in the press's own frame, all at time 0, read as a stroke without
    // timestamps until time passes.
    let (own, framed) = (run(&|i| f64::from(i) * 5.0), run(&|i| f64::from(i.div_ceil(3)) * 16.0));
    assert!((own - framed).abs() < 1e-9, "own times {own}, three per frame {framed}");
}

#[test]
fn smoothing_without_catch_up_stops_while_the_pointer_pauses() {
    let cfg = Smoothing { amount: 0.8, catch_up: false, catch_up_on_end: false, ..Default::default() };
    let mut s = Smoother::new(&cfg, 1.0);
    let mut out = Vec::new();
    s.push(StrokePoint::new(0.0, 0.0, 1.0), &mut out);
    s.push(StrokePoint { time: 16.0, ..StrokePoint::new(100.0, 0.0, 1.0) }, &mut out);
    let n = out.len();
    for t in [32.0, 48.0, 64.0] {
        s.push(StrokePoint { time: t, ..StrokePoint::new(100.0, 0.0, 1.0) }, &mut out);
    }
    assert_eq!(out.len(), n, "held still: the brush doesn't move");
}

#[test]
fn a_smoothed_brush_keeps_the_pressure_of_where_it_is_when_the_pen_lifts() {
    // #5713: a fast stroke at full pressure, lifted in the last sample. The brush trails far
    // behind the pointer; it used to take the lift's pressure there, and the end catch-up drew
    // a hairline from the trailing brush to the pointer.
    let pts: Vec<StrokePoint> =
        (0..=20).map(|i| StrokePoint { time: f64::from(i) * 4.0, ..StrokePoint::new(f64::from(i) * 10.0, 0.0, if i < 20 { 1.0 } else { 0.05 }) }).collect();
    let out = smooth_points(&Smoothing { amount: 0.8, catch_up_on_end: true, ..Default::default() }, 1.0, &pts);
    let (last, rest) = out.split_last().unwrap();
    assert_eq!((last.x, last.pressure), (200.0, 0.05), "the catch-up still ends at the pen's last sample");
    let lifted = rest.last().unwrap();
    assert!(lifted.x < 190.0, "the brush lags the pointer: {}", lifted.x);
    for p in rest {
        assert!(p.pressure > 0.5, "the trailing brush at x {} has pressure {}", p.x, p.pressure);
    }
}

#[test]
fn a_pulled_string_brush_takes_the_pose_along_the_string() {
    let ps = Smoothing { amount: 0.2, pulled_string: true, catch_up_on_end: false, ..Default::default() };
    let a = StrokePoint { rotation: 350.0, ..StrokePoint::new(0.0, 0.0, 1.0) };
    let b = StrokePoint { rotation: 10.0, tilt_x: 40.0, ..StrokePoint::new(100.0, 0.0, 0.0) };
    let out = smooth_points(&ps, 1.0, &[a, b]);
    // The 60 px string leaves the brush 40 % of the way to the pointer.
    let p = out.last().unwrap();
    assert!((p.x - 40.0).abs() < 1e-4, "{}", p.x);
    assert!((p.pressure - 0.6).abs() < 1e-4, "{}", p.pressure);
    assert!((p.tilt_x - 16.0).abs() < 1e-3, "{}", p.tilt_x);
    // Rotation the short way round: 350° + 40 % of 20°.
    assert!((p.rotation - 358.0).abs() < 1e-3, "{}", p.rotation);
}

#[test]
fn a_smoothed_brush_catches_up_with_a_pen_lifted_in_place() {
    // #7747: only the pressure changes while the pointer stands still. The brush lags in pose,
    // so catch-up must keep running and the stroke end at the pen's last pressure.
    let cfg = Smoothing { amount: 0.8, catch_up_on_end: true, ..Default::default() };
    let mut s = Smoother::new(&cfg, 1.0);
    let mut out = Vec::new();
    s.push(StrokePoint::new(50.0, 50.0, 1.0), &mut out);
    s.push(StrokePoint { time: 32.0, ..StrokePoint::new(50.0, 50.0, 0.0) }, &mut out);
    assert!(out.last().unwrap().pressure > 0.5, "the brush trails in pressure: {:?}", out.last());
    assert!(s.lagging(), "a pose behind the pointer is still catching up");
    // Held long enough, the brush arrives and stops asking for time.
    for i in 1..=1000 {
        s.push(StrokePoint { time: 32.0 + f64::from(i) * 16.0, ..StrokePoint::new(50.0, 50.0, 0.0) }, &mut out);
    }
    assert!(!s.lagging(), "{:?}", out.last());
    s.finish(&mut out);
    assert_eq!(out.last().unwrap().pressure, 0.0);
}

#[test]
fn catch_up_on_stroke_end_finishes_the_pose_of_a_still_pen() {
    // #7747: tilt, rotation and wheel changed in place; the end catch-up lands on all of them.
    let cfg = Smoothing { amount: 0.8, catch_up_on_end: true, ..Default::default() };
    let a = StrokePoint { rotation: 350.0, ..StrokePoint::new(50.0, 50.0, 1.0) };
    let b = StrokePoint { time: 16.0, tilt_x: 40.0, tilt_y: -20.0, rotation: 10.0, wheel: 0.5, ..StrokePoint::new(50.0, 50.0, 1.0) };
    let mut s = Smoother::new(&cfg, 1.0);
    let mut out = Vec::new();
    s.push(a, &mut out);
    s.push(b, &mut out);
    assert!(s.lagging());
    s.finish(&mut out);
    let p = out.last().unwrap();
    assert_eq!((p.tilt_x, p.tilt_y, p.rotation, p.wheel), (40.0, -20.0, 10.0, 0.5));
    // Nothing left to catch up: no extra point.
    let n = out.len();
    s.finish(&mut out);
    assert_eq!(out.len(), n);
}

#[test]
fn pose_axes_override_only_the_selected_stylus_components() {
    let input = StrokePoint {
        x: 20.0,
        y: 30.0,
        pressure: 0.71,
        pressure_present: true,
        tilt_x: 13.0,
        tilt_y: -27.0,
        rotation: 67.0,
        rotation_present: Some(true),
        wheel: 0.24,
        time: 73.0,
    };
    for enabled in [false, true] {
        for (x, y) in [(false, false), (true, false), (false, true), (true, true)] {
            let b: BrushSettings = serde_json::from_value(serde_json::json!({"pose": {
                "enabled": enabled, "tiltX": 45, "tiltY": -18,
                "overrideTiltX": x, "overrideTiltY": y,
                "pressure": 0.4, "rotation": 120
            }}))
            .unwrap();
            let mut expected = input;
            if enabled && x {
                expected.tilt_x = 45.0;
            }
            if enabled && y {
                expected.tilt_y = -18.0;
            }
            assert_eq!(crate::dynamics::apply_pose(&b, input), expected, "enabled={enabled}, X={x}, Y={y}");
        }
    }
}

#[test]
fn pose_axes_reach_dabs_and_pixels_at_all_rgba_depths() {
    let points = [
        StrokePoint { tilt_x: 13.0, tilt_y: -27.0, ..StrokePoint::new(20.0, 30.0, 0.71) },
        StrokePoint { tilt_x: -31.0, tilt_y: 42.0, ..StrokePoint::new(75.0, 45.0, 0.83) },
    ];
    for (x, y) in [(true, false), (false, true), (true, true)] {
        let b: BrushSettings = serde_json::from_value(serde_json::json!({
            "size": 20, "roundness": 0.47, "angle": -23,
            "pressureSize": false, "smoothing": {"enabled": false},
            "shapeDynamics": {"enabled": true, "brushProjection": true},
            "pose": {"enabled": true, "tiltX": 45, "tiltY": -18, "overrideTiltX": x, "overrideTiltY": y}
        }))
        .unwrap();
        let expected_points: Vec<_> =
            points.iter().map(|p| StrokePoint { tilt_x: if x { 45.0 } else { p.tilt_x }, tilt_y: if y { -18.0 } else { p.tilt_y }, ..*p }).collect();
        let mut expected_brush = b.clone();
        expected_brush.pose.enabled = false;
        let actual_dabs = dabs_of(&b, &points);
        let expected_dabs = dabs_of(&expected_brush, &expected_points);
        assert_eq!(actual_dabs.len(), expected_dabs.len());
        for (index, (actual, expected)) in actual_dabs.iter().zip(&expected_dabs).enumerate() {
            assert_eq!(actual, expected, "resolved tilt reaches dab {index}");
        }
        for format in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
            let mut actual = Surface::new(format);
            let mut expected = Surface::new(format);
            render_stroke(&mut actual, &b, &points, None, false, 1.0);
            render_stroke(&mut expected, &expected_brush, &expected_points, None, false, 1.0);
            assert!(actual.rgba(20, 30)[3] > 0.0, "the comparison includes painted pixels");
            for py in 0..80 {
                for px in 0..100 {
                    assert_eq!(actual.rgba(px, py), expected.rgba(px, py), "{format:?}, X={x}, Y={y}, pixel ({px},{py})");
                }
            }
        }
    }
}

#[test]
fn pose_axes_legacy_combined_override_and_existing_rotation_pressure_are_preserved() {
    let input = StrokePoint { tilt_x: 13.0, tilt_y: -27.0, pressure: 0.71, rotation: 67.0, ..Default::default() };
    for enabled in [false, true] {
        for legacy in [false, true] {
            let b: BrushSettings = serde_json::from_value(serde_json::json!({"pose": {
                "enabled": enabled, "tiltX": 45, "tiltY": -18, "overrideTilt": legacy,
                "pressure": 0.4, "overridePressure": true, "rotation": 120, "overrideRotation": true
            }}))
            .unwrap();
            let expected = StrokePoint {
                tilt_x: if enabled && legacy { 45.0 } else { input.tilt_x },
                tilt_y: if enabled && legacy { -18.0 } else { input.tilt_y },
                pressure: if enabled { 0.4 } else { input.pressure },
                rotation: if enabled { 120.0 } else { input.rotation },
                rotation_present: if enabled { Some(true) } else { input.rotation_present },
                ..input
            };
            assert_eq!(crate::dynamics::apply_pose(&b, input), expected);
            let stored = serde_json::to_vec(&b).unwrap();
            let restored: BrushSettings = serde_json::from_slice(&stored).unwrap();
            assert_eq!(crate::dynamics::apply_pose(&restored, input), expected, "legacy brush settings retain their painting behavior through persistence");
        }
    }
}

#[test]
fn pose_overrides_stylus_values() {
    let b = BrushSettings {
        size: 40.0,
        pose: Pose { enabled: true, pressure: 0.5, override_pressure: true, ..Default::default() },
        shape_dynamics: ShapeDynamics { enabled: true, size: Dynamic::controlled(Control::PenPressure), ..Default::default() },
        ..brush()
    };
    let d = dabs_of(&b, &line(0.0, 50.0, 0.0));
    assert!(d.iter().all(|x| (x.radius - 10.0).abs() < 1e-4));
}

#[test]
fn chunked_rendering_matches_one_shot() {
    let b = BrushSettings {
        size: 24.0,
        seed: 9,
        shape_dynamics: ShapeDynamics { enabled: true, size: Dynamic::jitter(0.5), angle: Dynamic::jitter(1.0), ..Default::default() },
        scattering: Scattering { enabled: true, scatter: Dynamic::jitter(1.0), both_axes: true, count: 2, ..Default::default() },
        texture: Texture { enabled: true, depth: 0.5, ..Default::default() },
        color_dynamics: ColorDynamics { enabled: true, hue_jitter: 0.5, ..Default::default() },
        color: [1.0, 0.0, 0.0, 1.0],
        ..brush()
    };
    let pts: Vec<StrokePoint> = (0..60).map(|i| StrokePoint::new(20.0 + i as f64 * 4.0, 60.0 + (i as f64 * 0.3).sin() * 30.0, 1.0)).collect();
    let mut one = Surface::new(PixelFormat::RGBA8);
    let d1 = render_stroke(&mut one, &b, &pts, None, false, 1.0);
    let mut inc = Surface::new(PixelFormat::RGBA8);
    let pre = inc.clone();
    let mut r = StrokeRenderer::new(&b, Some(inc.format()), 1.0);
    for ch in pts.chunks(7) {
        r.push(ch);
        r.composite(&pre, &mut inc, None, false, false);
    }
    r.finish();
    r.composite(&pre, &mut inc, None, false, false);
    assert_eq!(d1, r.bounds());
    for y in d1.y0..d1.y1 {
        for x in d1.x0..d1.x1 {
            assert_eq!(one.pixel(x, y), inc.pixel(x, y), "({x},{y})");
        }
    }
}

#[test]
fn paints_every_depth_and_model() {
    let b = BrushSettings { size: 8.0, color: [1.0, 0.0, 0.0, 1.0], ..brush() };
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk] {
        for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for alpha in [true, false] {
                let fmt = PixelFormat::new(mode, sample, alpha);
                let mut s = Surface::with_default(fmt, &photocraft_raster::from_rgba(&fmt, [1.0, 1.0, 1.0, 1.0]));
                let fancy = BrushSettings {
                    shape_dynamics: ShapeDynamics { enabled: true, size: Dynamic::jitter(0.3), ..Default::default() },
                    color_dynamics: ColorDynamics { enabled: true, brightness_jitter: 0.1, ..Default::default() },
                    texture: Texture { enabled: true, depth: 0.2, ..Default::default() },
                    ..b.clone()
                };
                for br in [&b, &fancy] {
                    render_stroke(&mut s, br, &line(5.0, 40.0, 5.0), None, false, 1.0);
                }
                let c = s.rgba(20, 5);
                let expect = photocraft_raster::to_rgba(&fmt, &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
                assert!((c[0] - expect[0]).abs() < 0.15 && (c[1] - expect[1]).abs() < 0.12, "{fmt:?} {c:?} vs {expect:?}");
                assert_eq!(s.pixel(20, 30), s.pixel(5000, 5000), "{fmt:?} untouched");
            }
        }
    }
}

#[test]
fn blend_mode_and_dissolve() {
    let mut s = Surface::new(PixelFormat::RGBA32F);
    s.fill_rect(Rect::new(0, 0, 100, 20), &[0.5, 0.5, 0.5, 1.0]);
    let b = BrushSettings { size: 10.0, color: [0.5, 0.5, 0.5, 1.0], mode: BlendMode::Multiply, ..brush() };
    render_stroke(&mut s, &b, &line(10.0, 90.0, 10.0), None, false, 1.0);
    assert!((s.rgba(50, 10)[0] - 0.25).abs() < 1e-4);
    let mut s = Surface::new(PixelFormat::RGBA32F);
    let b = BrushSettings { size: 30.0, opacity: 0.5, mode: BlendMode::Dissolve, ..brush() };
    render_stroke(&mut s, &b, &line(20.0, 80.0, 20.0), None, false, 1.0);
    let vals: Vec<f32> = (30..70).map(|x| s.rgba(x, 20)[3]).collect();
    assert!(vals.iter().all(|&v| v == 0.0 || v == 1.0) && vals.contains(&0.0) && vals.contains(&1.0));
}

#[test]
fn behind_preserves_native_channels_and_respects_alpha_selection_and_locks() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
        for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let fmt = PixelFormat::new(mode, sample, true);
            let b = BrushSettings { size: 12.0, behind: true, opacity: 0.5, color: [0.1, 0.3, 0.8, 1.0], ..brush() };
            let mut s = Surface::new(fmt);
            let native = photocraft_raster::from_rgba(&fmt, [0.8, 0.2, 0.1, 0.5]);
            s.fill_rect(Rect::new(0, 0, 12, 12), &native);
            let before = s.pixel(6, 6);
            let mut selection = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
            selection.fill_rect(Rect::new(0, 0, 8, 12), &[0.5]);
            render_stroke(&mut s, &b, &[StrokePoint::new(6.0, 6.0, 1.0)], Some(&selection), false, 1.0);
            let source = photocraft_raster::from_rgba(&fmt, b.color);
            let a = fmt.channels() - 1;
            let under = 0.25 * (1.0 - before[a]);
            let alpha = before[a] + under;
            let got = s.pixel(6, 6);
            assert!((got[a] - alpha).abs() < 0.005, "{fmt:?}: {got:?}");
            for c in 0..a {
                let expected = (before[c] * before[a] + source[c] * under) / alpha;
                assert!((got[c] - expected).abs() < 0.005, "{fmt:?} channel {c}: {got:?}, expected {expected}");
            }
            assert_eq!(s.pixel(9, 6), before, "outside selection");
            let locked = s.clone();
            render_stroke(&mut s, &b, &[StrokePoint::new(6.0, 6.0, 1.0)], None, true, 1.0);
            assert_eq!(s.read_region(Rect::new(0, 0, 12, 12)), locked.read_region(Rect::new(0, 0, 12, 12)), "locked transparency");
            s.fill_rect(Rect::new(0, 0, 12, 12), &photocraft_raster::from_rgba(&fmt, [0.8, 0.2, 0.1, 1.0]));
            let opaque = s.pixel(6, 6);
            render_stroke(&mut s, &b, &[StrokePoint::new(6.0, 6.0, 1.0)], None, false, 1.0);
            assert_eq!(s.pixel(6, 6), opaque, "opaque pixels");
        }
    }
}

#[test]
fn presets_render_and_round_trip() {
    let presets = crate::presets::builtin();
    assert!(presets.len() >= 12);
    for p in &presets {
        let j = serde_json::to_string(p).unwrap();
        let back: BrushPreset = serde_json::from_str(&j).unwrap();
        assert_eq!(&back, p, "{}", p.name);
        let mut s = Surface::new(PixelFormat::RGBA8);
        let pts: Vec<StrokePoint> = (0..20).map(|i| StrokePoint { time: i as f64 * 16.0, ..StrokePoint::new(40.0 + i as f64 * 8.0, 60.0, 0.8) }).collect();
        let dmg = render_stroke(&mut s, &p.brush, &pts, None, false, 1.0);
        assert!(!dmg.is_empty(), "{}", p.name);
        assert!(alpha_sum(&s, dmg) > 10.0, "{} painted nothing", p.name);
    }
    // Partial JSON fills defaults.
    let b: BrushSettings = serde_json::from_str(r#"{"size": 50, "scattering": {"enabled": true, "scatter": {"jitter": 2}}, "pressure_size": false}"#).unwrap();
    assert_eq!(b.size, 50.0);
    assert!(b.scattering.enabled && b.scattering.count == 1 && !b.pressure_size);
    assert_eq!(b.hardness, 1.0);
}

#[test]
fn protect_texture_keeps_pattern() {
    let presets = crate::presets::builtin();
    let chalk = crate::presets::find(&presets, "chalk").unwrap().brush.clone();
    let canvas = crate::presets::find(&presets, "Canvas Texture").unwrap().brush.clone();
    let cur = BrushSettings { protect_texture: true, ..chalk.clone() };
    let next = canvas.clone().with_protected_texture(&cur);
    assert_eq!(next.texture.pattern, chalk.texture.pattern);
    assert_eq!(next.texture.mode, canvas.texture.mode);
    assert_eq!(canvas.clone().with_protected_texture(&chalk).texture.pattern, canvas.texture.pattern);
}

#[test]
fn tail_preview_shows_the_stroke_as_finishing_it_would() {
    // Live previews draw the smoothing catch-up tail before the stroke ends: compositing the
    // tail preview over the incremental composite gives exactly the finished stroke.
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U16, true);
    let b = BrushSettings { size: 9.0, smoothing: Smoothing { amount: 0.7, catch_up_on_end: true, ..Default::default() }, ..brush() };
    let pts: Vec<StrokePoint> = (0..12).map(|i| StrokePoint::new(5.0 + i as f64 * 9.0, 20.0 + (i % 3) as f64 * 7.0, 1.0)).collect();
    let pre = Surface::new(fmt);
    let mut live = pre.clone();
    let mut r = StrokeRenderer::new(&b, Some(fmt), 1.0);
    r.push(&pts);
    r.composite(&pre, &mut live, None, false, false);
    let mut tail = r.tail_preview().expect("the brush lags: there is a tail");
    tail.composite(&pre, &mut live, None, false, false);
    let mut done = pre.clone();
    render_stroke(&mut done, &b, &pts, None, false, 1.0);
    assert!((0..60).all(|y| (0..120).all(|x| live.rgba(x, y) == done.rgba(x, y))));
    // Without smoothing (and past the first dab) finishing adds nothing.
    let unsmoothed = BrushSettings { smoothing: Smoothing { enabled: false, ..Default::default() }, ..brush() };
    let mut r = StrokeRenderer::new(&unsmoothed, Some(fmt), 1.0);
    r.push(&pts);
    assert!(r.tail_preview().is_none());
}

#[test]
fn sampled_dabs_are_the_same_in_their_tight_box_with_rows_cut_to_the_tip() {
    // A sampled dab is computed over the rotated tip's own box, and in each row only where the
    // tip can land; at any angle (just off a right angle too), flip, roundness and projection,
    // the pixels match scanning the whole square that fits any rotation, which is 0 elsewhere.
    let tip = GrayTile::from_fn(37, 23, |x, y| 0.05 + ((x * 7 + y * 13) % 11) as f32 / 11.0);
    let dual = DualBrush { enabled: true, tip: TipShape::Sampled(GrayTile::from_fn(15, 40, |x, _| 0.1 + (x % 3) as f32 / 3.0)), ..Default::default() };
    let b = BrushSettings { tip: TipShape::Sampled(tip).into(), dual_brush: dual, ..brush() };
    let ctx = BrushContext::new(&b);
    let half_pi = std::f32::consts::FRAC_PI_2;
    for angle in [0.0, 0.3, -1.1, half_pi, half_pi + 1e-6, half_pi - 3e-7, 3.0, std::f32::consts::PI] {
        for (roundness, flip, proj) in [(1.0, false, 1.0), (0.35, true, 1.0), (0.8, false, 0.4)] {
            let d = Dab { angle, roundness, flip_x: flip, proj_scale: proj, proj_angle: 0.7, ..Dab::round(Point::new(60.3, 41.7), 40.0, 0.9) };
            for dual in [false, true] {
                let what = format!("angle {angle}, roundness {roundness}, flip {flip}, projection {proj}, dual {dual}");
                let r = ctx.dab_rect(&d, dual);
                let square = crate::render::rect_around(&d, d.radius * std::f32::consts::SQRT_2);
                let (mut cut, mut full) = (Vec::new(), Vec::new());
                ctx.rasterize(&d, dual, r, &mut cut);
                crate::render::FULL_SCAN.with(|f| f.set(true));
                ctx.rasterize(&d, dual, square, &mut full);
                crate::render::FULL_SCAN.with(|f| f.set(false));
                assert!(full.iter().any(|&v| v > 0.0), "{what}");
                let (sw, rw) = (square.width() as i32, r.width() as i32);
                for y in square.y0..square.y1 {
                    for x in square.x0..square.x1 {
                        let v = full[((y - square.y0) * sw + (x - square.x0)) as usize];
                        let got = if r.contains(x, y) { cut[((y - r.y0) * rw + (x - r.x0)) as usize] } else { 0.0 };
                        assert!(v == got, "{what}: pixel ({x}, {y}) is {got}, scanning the square gives {v}");
                    }
                }
            }
        }
    }
}

#[test]
fn composite_live_shows_the_finished_stroke_after_every_chunk() {
    // A big smoothed Dual Brush stroke: its tail spans many coverage tiles and moves every step,
    // so the tiles it redraws, the ones it leaves and the ones the stroke covers all occur. The
    // zigzag's corners are cut by the smoothing, so earlier tails reach where the stroke never
    // paints and must be taken back.
    let dual = DualBrush { enabled: true, size: 90.0, spacing: 0.3, mode: MaskMode::Overlay, roundness: 0.7, ..Default::default() };
    let b = BrushSettings { size: 70.0, hardness: 0.3, spacing: 0.05, dual_brush: dual, smoothing: Smoothing { amount: 0.9, ..Default::default() }, ..brush() };
    let pts: Vec<StrokePoint> = (0..40).map(|i| StrokePoint::new(60.0 + i as f64 * 8.0, if i % 8 < 4 { 60.0 } else { 160.0 }, 1.0)).collect();
    for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
        let pre = Surface::with_default(fmt, &[0.2, 0.5, 0.9, 1.0]);
        let mut live = pre.clone();
        let mut r = StrokeRenderer::new(&b, Some(fmt), 1.0);
        let mut tail = Rect::EMPTY;
        for (n, chunk) in pts.chunks(3).enumerate() {
            r.push(chunk);
            tail = r.composite_live(tail, &pre, &mut live, None, false).1;
            let mut done = pre.clone();
            render_stroke(&mut done, &b, &pts[..(n * 3 + chunk.len())], None, false, 1.0);
            let same = (0..220).all(|y| (0..480).all(|x| live.rgba(x, y) == done.rgba(x, y)));
            assert!(same, "{fmt:?}: after chunk {n} the live preview differs from the finished stroke");
        }
    }
}

#[test]
fn composite_live_redraws_only_tiles_whose_coverage_changed() {
    let fmt = PixelFormat::RGBA8;
    let hard = BrushSettings { size: 300.0, hardness: 1.0, spacing: 0.05, ..brush() };
    let mut fading = BrushSettings { opacity: 0.8, ..hard.clone() };
    fading.transfer.enabled = true;
    fading.transfer.opacity.control = Control::PenPressure;
    let mut coloured = hard.clone();
    coloured.color_dynamics.enabled = true;
    coloured.color_dynamics.hue_jitter = 0.5;
    let wet = BrushSettings { wet_edges: true, hardness: 0.5, ..hard.clone() };
    // Back and forth with changing pressure: full tiles, and tiles a stronger dab still lifts. The
    // pointer darts down at the end of every chunk, so the smoothing tail reaches where the stroke
    // never paints and must be taken back.
    let pts: Vec<StrokePoint> =
        (0..24).map(|i| StrokePoint::new(260.0 + f64::from(i % 9) * 35.0, if i % 3 == 2 { 380.0 } else { 160.0 }, 0.3 + (i % 7) as f32 * 0.1)).collect();
    let thin = BrushSettings { size: 40.0, ..hard.clone() };
    for (name, base) in [("hard", &hard), ("thin", &thin), ("pressure opacity", &fading), ("colour per dab", &coloured), ("wet edges", &wet)] {
        let b = BrushSettings { smoothing: Smoothing { amount: 0.9, catch_up_on_end: true, ..Default::default() }, ..base.clone() };
        let pre = Surface::with_default(fmt, &[0.2, 0.5, 0.9, 1.0]);
        let mut live = pre.clone();
        let mut r = StrokeRenderer::new(&b, Some(fmt), 1.0);
        let mut tail = Rect::EMPTY;
        for (n, chunk) in pts.chunks(3).enumerate() {
            r.push(chunk);
            tail = r.composite_live(tail, &pre, &mut live, None, false).1;
            let mut done = pre.clone();
            render_stroke(&mut done, &b, &pts[..n * 3 + chunk.len()], None, false, 1.0);
            let all = Rect::new(0, 0, 800, 600);
            assert!(live.read_region(all) == done.read_region(all), "{name}: after chunk {n} the live preview differs from the finished stroke");
        }
    }
    // The stroke moves on past a tile it has filled: a mark left there stays, the tile is not redrawn.
    let b = BrushSettings { smoothing: Smoothing { enabled: false, ..Default::default() }, ..hard };
    let pre = Surface::new(fmt);
    let mut live = pre.clone();
    let mut r = StrokeRenderer::new(&b, Some(fmt), 1.0);
    r.push(&line(200.0, 400.0, 200.0));
    r.composite_live(Rect::EMPTY, &pre, &mut live, None, false);
    let mark = Rect::new(300, 200, 301, 201);
    live.write_region(mark, &[1.0, 1.0, 1.0, 1.0]);
    r.push(&line(400.0, 430.0, 200.0));
    assert!(!r.composite_live(Rect::EMPTY, &pre, &mut live, None, false).0.is_empty());
    assert_eq!(live.read_region(mark), [1.0, 1.0, 1.0, 1.0]);
}

#[test]
fn live_union_of_passes_matches_merging_the_finished_passes_after_every_chunk() {
    // Symmetric painting previews the stroke and its mirrors with `composite_union_live`, which
    // redraws only changed tiles; after every chunk the target must be exactly what finishing
    // every pass and merging them with `composite_union_many` gives (the commit takes these pixels).
    let base = BrushSettings { size: 14.0, hardness: 0.6, opacity: 0.6, ..brush() };
    let mut brushes = vec![base.clone()];
    brushes.push(BrushSettings { smoothing: Smoothing { amount: 0.7, catch_up_on_end: true, ..Default::default() }, ..base.clone() });
    let mut b = base.clone();
    b.dual_brush.enabled = true;
    b.dual_brush.size = 6.0;
    b.dual_brush.scatter = 1.5;
    brushes.push(b);
    let mut b = base.clone();
    b.color_dynamics.enabled = true;
    b.color_dynamics.hue_jitter = 0.5;
    brushes.push(b);
    brushes.push(BrushSettings { wet_edges: true, ..base.clone() });
    brushes.push(BrushSettings { mode: BlendMode::Dissolve, ..base.clone() });
    brushes.push(BrushSettings { behind: true, ..base.clone() });
    brushes.push(BrushSettings { erase: true, ..base.clone() });
    let mut b = base.clone();
    b.texture.enabled = true;
    b.texture.each_tip = false;
    brushes.push(b);
    let stroke: Vec<StrokePoint> = (0..40).map(|i| StrokePoint::new(30.0 + i as f64 * 3.7, 40.0 + 25.0 * (i as f64 / 5.0).sin(), 1.0)).collect();
    // Mirrors about x = 100 and y = 75; the first point sits near the vertical axis so passes overlap.
    let mirror = |fx: bool, fy: bool| -> Vec<StrokePoint> {
        stroke.iter().map(|p| StrokePoint::new(if fx { 200.0 - p.x } else { p.x }, if fy { 150.0 - p.y } else { p.y }, p.pressure)).collect()
    };
    let paths = [stroke.clone(), mirror(true, false), mirror(false, true), mirror(true, true)];
    let area = Rect::new(-20, -20, 240, 190);
    let mut sel = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    let sel_rect = Rect::new(0, 0, 160, 120);
    sel.write_region(sel_rect, &(0..160 * 120).map(|i| ((i % 160) as f32 / 120.0).min(1.0)).collect::<Vec<_>>());
    for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let fmt = PixelFormat::new(ColorMode::Rgb, sample, true);
        let mut pre = Surface::new(fmt);
        let fill = Rect::new(10, 10, 190, 140);
        let n = fmt.channels();
        let px: Vec<f32> =
            (0..fill.width() * fill.height()).flat_map(|i| [(i % 7) as f32 / 7.0, 0.5, (i % 13) as f32 / 13.0, 0.8].into_iter().take(n)).collect();
        pre.write_region(fill, &px);
        for (bi, b) in brushes.iter().enumerate() {
            // (passes included at each chunk, selection): two passes from the start; four, of
            // which two join part-way.
            for (four, selection) in [(false, None), (true, None), (true, Some(&sel))] {
                let mut renderers: Vec<StrokeRenderer> = (0..4).map(|_| StrokeRenderer::new(b, Some(fmt), 1.0)).collect();
                let mut live = crate::render::UnionLive::default();
                let mut target = pre.clone();
                let (mut at, mut chunk, mut merged) = (0, 1, 0);
                while at < stroke.len() {
                    let end = (at + chunk).min(stroke.len());
                    for (r, path) in renderers.iter_mut().zip(&paths) {
                        r.push(&path[at..end]);
                    }
                    let count = if four && at >= 12 { 4 } else { 2 };
                    let full = merged != count;
                    merged = count;
                    let mut passes: Vec<&mut StrokeRenderer> = renderers.iter_mut().take(count).collect();
                    StrokeRenderer::composite_union_live(&mut passes, &mut live, full, &pre, &mut target, selection, false);
                    let finished: Vec<StrokeRenderer> = renderers
                        .iter()
                        .take(count)
                        .map(|r| {
                            let mut r = r.clone();
                            r.finish();
                            r
                        })
                        .collect();
                    let mut expected = pre.clone();
                    finished[0].composite_union_many(&finished[1..], &pre, &mut expected, selection, false);
                    assert!(
                        target.read_region(area) == expected.read_region(area),
                        "{sample:?}, brush {bi}, four {four}, selection {}, points ..{end}",
                        selection.is_some()
                    );
                    assert_eq!(live.bounds(), finished.iter().fold(Rect::EMPTY, |r, f| r.union(&f.bounds())));
                    at = end;
                    chunk = chunk % 3 + 1;
                }
            }
        }
    }
}

// ---------- Tilt Scale, Brush Projection, speed spacing, locks, mixer transfer ----------

/// Coverage extent (pixels above half coverage) of a rasterised dab along x and y through its centre.
fn extents(b: &BrushSettings, d: &Dab) -> (usize, usize) {
    let r = raster(b, d);
    let (cx, cy) = (d.center.x.floor() as i32, d.center.y.floor() as i32);
    let w = (r.0.x0..r.0.x1).filter(|&x| at(&r, x, cy) > 0.5).count();
    let h = (r.0.y0..r.0.y1).filter(|&y| at(&r, cx, y) > 0.5).count();
    (w, h)
}

fn pen(x: f64, y: f64, tilt_x: f32, tilt_y: f32, rotation: f32) -> StrokePoint {
    StrokePoint { tilt_x, tilt_y, rotation, ..StrokePoint::new(x, y, 1.0) }
}

#[test]
fn tilt_scale_stretches_the_tip_height_with_pen_tilt() {
    let mk = |scale: f32| BrushSettings {
        size: 40.0,
        shape_dynamics: ShapeDynamics { enabled: true, size: Dynamic::controlled(Control::PenTilt), tilt_scale: scale, ..Default::default() },
        ..brush()
    };
    let upright = [pen(50.0, 50.0, 0.0, 0.0, 0.0)];
    let tilted = [pen(50.0, 50.0, 45.0, 0.0, 0.0)];
    // 0 % (the default) and an upright pen leave the tip round.
    for d in [dabs_of(&mk(0.0), &tilted)[0], dabs_of(&mk(2.0), &upright)[0]] {
        let (w, h) = extents(&mk(2.0), &d);
        assert!(w.abs_diff(40) <= 1 && h.abs_diff(40) <= 1, "{w}×{h}");
    }
    // Height × (1 + scale × 45°/90°): 60 at 100 %, 80 at 200 %; the width stays 40.
    for (scale, tall) in [(1.0, 60), (2.0, 80)] {
        let d = dabs_of(&mk(scale), &tilted)[0];
        assert_eq!((d.radius, d.roundness), (20.0, 1.0));
        let (w, h) = extents(&mk(scale), &d);
        assert!(w.abs_diff(40) <= 1 && h.abs_diff(tall) <= 2, "{scale}: {w}×{h}");
    }
    // Only with the size control on Pen Tilt.
    let mut b = mk(2.0);
    b.shape_dynamics.size.control = Control::PenPressure;
    assert_eq!(dabs_of(&b, &tilted)[0].height, 1.0);
    // Rendered strokes differ.
    let a = paint(&mk(0.0), &[pen(20.0, 60.0, 60.0, 0.0, 0.0), pen(120.0, 60.0, 60.0, 0.0, 0.0)], 0, 0);
    let c = paint(&mk(2.0), &[pen(20.0, 60.0, 60.0, 0.0, 0.0), pen(120.0, 60.0, 60.0, 0.0, 0.0)], 0, 0);
    let area = Rect::new(0, 0, 160, 120);
    assert!(alpha_sum(&c, area) > alpha_sum(&a, area) * 1.5, "{} vs {}", alpha_sum(&c, area), alpha_sum(&a, area));
}

#[test]
fn a_leaning_pen_grows_the_dab_whatever_the_direction() {
    let b = BrushSettings {
        size: 41.0,
        shape_dynamics: ShapeDynamics { enabled: true, size: Dynamic::controlled(Control::PenTilt), tilt_scale: 2.0, ..Default::default() },
        ..brush()
    };
    // Measured heights of a 41 px tip at Tilt Scale 200 %; its width stays 41 (#27096).
    for (tilt, tall) in [(0.0, 41), (10.0, 51), (20.0, 61), (30.0, 69), (45.0, 83), (60.0, 97), (75.0, 111), (89.0, 125)] {
        for (x, y) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.6, -0.8)] {
            let d = dabs_of(&b, &[pen(80.5, 80.5, tilt * x, tilt * y, 0.0)])[0];
            let (w, h) = extents(&b, &d);
            assert!(w.abs_diff(41) <= 2 && h.abs_diff(tall) <= 3, "{tilt}° towards ({x}, {y}): {w}×{h}, not 41×{tall}");
        }
    }
    // Roundness on Pen Tilt still falls with the lean, on top of the stretch.
    let mut both = b.clone();
    both.shape_dynamics.roundness = Dynamic { minimum: 0.25, ..Dynamic::controlled(Control::PenTilt) };
    let mut alone = both.clone();
    alone.shape_dynamics.size.control = Control::Off;
    let leaning = [pen(80.5, 80.5, 45.0, 0.0, 0.0)];
    assert!(dabs_of(&both, &leaning)[0].roundness < 1.0);
    assert_eq!(dabs_of(&both, &leaning)[0].roundness, dabs_of(&alone, &leaning)[0].roundness);
}

#[test]
fn pen_tilt_stretches_the_rotated_tip_in_document_y() {
    let mut b = BrushSettings {
        size: 60.0,
        hardness: 1.0,
        shape_dynamics: ShapeDynamics { enabled: true, size: Dynamic::controlled(Control::PenTilt), tilt_scale: 2.0, ..Default::default() },
        ..brush()
    };
    let p = pen(80.5, 80.5, 45.0, 0.0, 0.0);
    for (angle, control, roundness) in [(45.0, Control::Off, 1.0), (90.0, Control::Off, 0.5), (0.0, Control::PenTilt, 1.0)] {
        b.angle = angle;
        b.roundness = roundness;
        b.shape_dynamics.angle = Dynamic::controlled(control);
        let d = dabs_of(&b, &[p])[0];
        let (w, h) = extents(&b, &d);
        assert!(w.abs_diff((b.size * roundness) as usize) <= 1 && h.abs_diff(120) <= 1, "{angle}° {control:?}: {w}×{h}");
    }
    // A sampled square turns with the tip, but its stretch and the Mixer load stay vertical.
    b.shape_dynamics.angle = Dynamic::default();
    b.angle = 90.0;
    b.tip = TipShape::Sampled(GrayTile::from_fn(32, 32, |_, _| 1.0)).into();
    let d = dabs_of(&b, &[p])[0];
    let (w, h) = extents(&b, &d);
    assert!(h > w + w / 2, "{w}×{h}");
    let load = vec![[1.0; 4]; 64 * 64];
    assert!(crate::mixer::load_at(&load, &d, 80.5, 125.5)[3] > 0.5);
}

#[test]
fn pen_tilt_scales_both_axes_by_pressure_above_the_minimum() {
    let mut b = BrushSettings {
        size: 60.0,
        hardness: 1.0,
        shape_dynamics: ShapeDynamics { enabled: true, size: Dynamic::controlled(Control::PenTilt), tilt_scale: 2.0, ..Default::default() },
        ..brush()
    };
    let mouse = dabs_of(&b, &[StrokePoint::without_pressure(80.5, 80.5)])[0];
    assert_eq!(extents(&b, &mouse), extents(&b, &dabs_of(&b, &[StrokePoint::new(80.5, 80.5, 1.0)])[0]));
    for (pressure, minimum, diameter) in [(1.0, 0.0, 60), (0.5, 0.0, 30), (0.25, 0.5, 38)] {
        b.shape_dynamics.size.minimum = minimum;
        for tilt_x in [0.0, 45.0] {
            let p = StrokePoint { tilt_x, ..StrokePoint::new(80.5, 80.5, pressure) };
            let (w, h) = extents(&b, &dabs_of(&b, &[p])[0]);
            let height = if tilt_x == 0.0 { diameter } else { diameter * 2 };
            assert!(w.abs_diff(diameter) <= 1 && h.abs_diff(height) <= 1, "{pressure}, {minimum}, {tilt_x}°: {w}×{h}");
        }
    }
}

#[test]
fn spacing_follows_the_short_axis_of_a_stretched_tip() {
    let turned_step = |roundness: f32, tilt: f32, angle: f32| {
        let b = BrushSettings {
            size: 40.0,
            roundness,
            angle,
            shape_dynamics: ShapeDynamics { enabled: true, size: Dynamic::controlled(Control::PenTilt), tilt_scale: 2.0, ..Default::default() },
            ..brush()
        };
        crate::dynamics::DabBuilder::new(&b).step_len(&pen(0.0, 0.0, tilt, 0.0, 0.0))
    };
    // Turning the flat tip upright leaves its short axis horizontal and unstretched.
    let step = |roundness, tilt| turned_step(roundness, tilt, 0.0);
    assert!((turned_step(0.4, 45.0, 90.0) - step(0.4, 0.0)).abs() < 1e-5);
    // A flat tip spaces by its height until the lean makes that the longer side.
    assert!(step(0.4, 0.0) < step(0.4, 30.0) && step(0.4, 30.0) < step(0.4, 89.0));
    assert_eq!(step(0.4, 89.0), step(1.0, 0.0));
    assert_eq!(step(1.0, 89.0), step(1.0, 0.0));
}

#[test]
fn a_tall_tip_is_not_clipped_by_its_bounds() {
    let sampled = TipShape::Sampled(GrayTile::from_fn(8, 8, |_, _| 1.0));
    for (tip, aliased, angle) in [(TipShape::Round, false, 0.0), (TipShape::Round, false, 0.7), (TipShape::Round, true, 1.5), (sampled, false, 0.7)] {
        let ctx = BrushContext::new(&BrushSettings { tip: tip.into(), aliased, hardness: 0.0, size: 40.0, ..brush() });
        let d = Dab { height: 3.0, angle, ..Dab::round(Point::new(100.3, 100.6), 20.0, 1.0) };
        let total = |rect: Rect| {
            let mut out = Vec::new();
            ctx.rasterize(&d, false, rect, &mut out);
            out.iter().sum::<f32>()
        };
        let (inside, all) = (total(ctx.dab_rect(&d, false)), total(Rect::new(-100, -100, 300, 300)));
        assert!(inside > 0.0 && (all - inside).abs() < 1e-3, "aliased {aliased}, angle {angle}: {inside} of {all}");
    }
}

#[test]
fn a_stretched_thin_tip_keeps_its_drawn_height_everywhere() {
    // The renderer floors the half height at 0.5 px, then stretches it: the Mixer load reaches as far.
    let thin = Dab { roundness: 0.01, height: 3.0, ..Dab::round(Point::new(40.0, 40.0), 10.0, 1.0) };
    let load = vec![[1.0; 4]; 64 * 64];
    assert!(crate::mixer::load_at(&load, &thin, 40.0, 41.2)[3] > 0.0);
    // A small Pencil tip is always the full square, so its roundness must not shift the stretched one.
    let pencil = BrushSettings { size: 2.0, aliased: true, ..brush() };
    let rows = |roundness: f32| {
        let d = Dab { roundness, height: 3.0, ..Dab::round(Point::new(40.0, 40.0), 1.0, 1.0) };
        raster(&pencil, &d)
    };
    assert_eq!(rows(0.1), rows(1.0));
}

#[test]
fn tilt_scale_height_is_capped_and_survives_bad_values() {
    let mk = |size: f32, scale: f32| BrushSettings {
        size,
        shape_dynamics: ShapeDynamics { enabled: true, size: Dynamic::controlled(Control::PenTilt), tilt_scale: scale, ..Default::default() },
        ..brush()
    };
    let d = dabs_of(&mk(4000.0, 2.0), &[pen(0.0, 0.0, 90.0, 0.0, 0.0)])[0];
    assert!(2.0 * d.radius * d.height <= crate::MAX_BRUSH_SIZE + 0.5 && d.height > 1.0, "{}", d.height);
    for scale in [f32::NAN, f32::INFINITY, -1.0, 1e30] {
        for tilt in [f32::NAN, f32::INFINITY, -1e30] {
            for d in dabs_of(&mk(20.0, scale), &[pen(0.0, 0.0, tilt, 0.0, 0.0)]) {
                assert!(d.height.is_finite() && (1.0..=3.0).contains(&d.height), "scale {scale}, tilt {tilt}: {}", d.height);
            }
        }
    }
    for height in [f32::NAN, f32::INFINITY, -5.0, 1e30] {
        let d = Dab { height, ..Dab::round(Point::new(30.0, 30.0), 10.0, 1.0) };
        let (rect, _) = raster(&brush(), &d);
        assert!(rect.width() < 100 && rect.height() < 100, "{height}: {rect:?}");
    }
}

#[test]
fn brush_projection_foreshortens_a_flat_tip_along_tilt_and_turns_with_rotation() {
    // A flat tip was not measured and keeps the foreshortening; a round one lengthens (`brush_projection_lean_tests`).
    let mk = |on: bool| BrushSettings {
        size: 40.0,
        roundness: 0.9,
        shape_dynamics: ShapeDynamics { enabled: true, brush_projection: on, ..Default::default() },
        ..brush()
    };
    // Tilted 60° towards +x: the tip is foreshortened to cos 60° = ½ along x.
    let pts = [pen(50.0, 50.0, 60.0, 0.0, 0.0)];
    let d = dabs_of(&mk(true), &pts)[0];
    assert!((d.proj_scale - 0.5).abs() < 1e-4 && d.proj_angle.abs() < 1e-5, "{d:?}");
    let (w, h) = extents(&mk(true), &d);
    assert!((w as i32 - 20).abs() <= 2 && h >= 34, "{w}×{h}");
    // Tilted along y instead: foreshortened vertically.
    let d = dabs_of(&mk(true), &[pen(50.0, 50.0, 0.0, 60.0, 0.0)])[0];
    let (w, h) = extents(&mk(true), &d);
    assert!(w >= 38 && (h as i32 - 18).abs() <= 2, "{w}×{h}");
    // Off: the tilt doesn't touch the tip.
    let d = dabs_of(&mk(false), &pts)[0];
    assert_eq!((d.proj_scale, d.angle), (1.0, 0.0));
    assert_eq!(extents(&mk(false), &d), (40, 36));
    // Barrel rotation turns the tip (an elliptical one shows it).
    let mut b = mk(true);
    b.roundness = 0.5;
    let d = dabs_of(&b, &[pen(50.0, 50.0, 0.0, 0.0, 90.0)])[0];
    assert!((d.angle.to_degrees() - 90.0).abs() < 1e-3);
    let (w, h) = extents(&b, &d);
    assert!(w < h, "{w}×{h}");
    // Dual-brush dabs are never projected.
    let ctx = BrushContext::new(&mk(true));
    let dd = Dab { proj_scale: 0.3, ..Dab::round(Point::new(50.0, 50.0), 20.0, 1.0) };
    let (r, mut a, mut c) = (ctx.dab_rect(&dd, true), Vec::new(), Vec::new());
    ctx.rasterize(&dd, true, r, &mut a);
    ctx.rasterize(&Dab { proj_scale: 1.0, ..dd }, true, r, &mut c);
    assert_eq!(a, c);
}

#[test]
fn spacing_off_spaces_dabs_by_pointer_speed() {
    let mut b = BrushSettings { size: 20.0, spacing_enabled: false, ..brush() };
    let timed = |ms: f64| vec![StrokePoint { time: 0.0, ..StrokePoint::new(0.0, 10.0, 1.0) }, StrokePoint { time: ms, ..StrokePoint::new(100.0, 10.0, 1.0) }];
    // 100 px in 400 ms: a dab every 8 ms = every 2 px; in 40 ms: every 20 px.
    let slow = dabs_of(&b, &timed(400.0)).len();
    let fast = dabs_of(&b, &timed(40.0)).len();
    assert_eq!((slow, fast), (51, 6));
    // Never denser than half a pixel, however slow.
    assert!(dabs_of(&b, &timed(1.0e9)).len() <= 201);
    // No timestamps (a ⇧-click line): spaced by distance like Spacing on, not a dab per point.
    let pts = [StrokePoint::new(0.0, 10.0, 1.0), StrokePoint::new(90.0, 10.0, 1.0), StrokePoint::new(100.0, 10.0, 1.0)];
    let checked = BrushSettings { spacing_enabled: true, ..b.clone() };
    assert_eq!(dabs_of(&b, &pts).len(), dabs_of(&checked, &pts).len());
    assert!(dabs_of(&b, &pts).len() > 3);
    // Checked: fixed spacing (25 % of 20 px = 5 px) whatever the speed.
    b.spacing_enabled = true;
    assert_eq!(dabs_of(&b, &timed(400.0)).len(), dabs_of(&b, &timed(40.0)).len());
    // Chunked input gives the same dabs.
    b.spacing_enabled = false;
    let pts: Vec<StrokePoint> = (0..20).map(|i| StrokePoint { time: f64::from(i) * 13.0, ..StrokePoint::new(f64::from(i) * 7.0, 10.0, 1.0) }).collect();
    let one = dabs_of(&b, &pts);
    let mut g = crate::dynamics::DabGenerator::new(&b, 1.0);
    let (mut out, mut dual) = (Vec::new(), Vec::new());
    for c in pts.chunks(3) {
        g.push(c, &mut out, &mut dual);
    }
    g.finish(&mut out, &mut dual);
    assert_eq!(one, out);
}

#[test]
fn locked_sections_survive_picking_a_preset() {
    let presets = crate::presets::builtin();
    let chalk = crate::presets::find(&presets, "chalk").unwrap().brush.clone();
    let mut cur = BrushSettings {
        scattering: Scattering { enabled: true, count: 5, ..Default::default() },
        transfer: Transfer { enabled: true, wetness: Dynamic::jitter(0.4), ..Default::default() },
        noise: true,
        ..brush()
    };
    // Unlocked: the preset's sections win.
    let next = chalk.clone().picked_over(&cur);
    assert_eq!(next.scattering, chalk.scattering);
    assert_eq!(next.noise, chalk.noise);
    // Locked: the current sections stay, and so do the locks.
    cur.locks = SectionLocks { scattering: true, transfer: true, noise: true, ..Default::default() };
    let next = chalk.clone().picked_over(&cur);
    assert_eq!(next.scattering, cur.scattering);
    assert_eq!(next.transfer, cur.transfer);
    assert!(next.noise);
    assert_eq!(next.locks, cur.locks);
    // Unlocked sections still come from the preset.
    assert_eq!(next.texture, chalk.texture);
    assert_eq!(next.tip, chalk.tip);
}

#[test]
fn transfer_wetness_and_mix_vary_per_dab() {
    let b = BrushSettings {
        transfer: Transfer {
            enabled: true,
            wetness: Dynamic::controlled(Control::PenPressure),
            mix: Dynamic { jitter: 1.0, minimum: 0.25, ..Default::default() },
            ..Default::default()
        },
        ..brush()
    };
    let pts = [StrokePoint::new(0.0, 0.0, 0.3), StrokePoint::new(60.0, 0.0, 0.3)];
    let d = dabs_of(&b, &pts);
    assert!(d.iter().all(|x| (x.wet - 0.3).abs() < 1e-5));
    assert!(d.iter().all(|x| (0.25..=1.0).contains(&x.mix)) && d.iter().any(|x| x.mix < 0.9));
    // Transfer off: as set.
    let d = dabs_of(&brush(), &pts);
    assert!(d.iter().all(|x| x.wet == 1.0 && x.mix == 1.0));
    // New fields round-trip and old JSON loads with neutral values.
    let full = BrushSettings {
        spacing_enabled: false,
        shape_dynamics: ShapeDynamics { tilt_scale: 1.5, brush_projection: true, ..Default::default() },
        locks: SectionLocks { texture: true, ..Default::default() },
        mixer: crate::mixer::MixerSettings { wet: 0.9, sample_all_layers: true, ..Default::default() },
        ..b
    };
    let back: BrushSettings = serde_json::from_value(serde_json::to_value(&full).unwrap()).unwrap();
    assert_eq!(back, full);
    let old: BrushSettings = serde_json::from_str(r#"{"size": 12, "shapeDynamics": {"enabled": true}, "transfer": {"enabled": true}}"#).unwrap();
    assert!(old.spacing_enabled && !old.shape_dynamics.brush_projection && old.shape_dynamics.tilt_scale == 0.0 && old.locks == SectionLocks::default());
    assert_eq!(old.mixer, crate::mixer::MixerSettings::default());
}

/// Primary and Dual Brush dabs of a stroke (the generator, as the renderer drives it).
fn all_dabs(b: &BrushSettings, pts: &[StrokePoint]) -> (Vec<Dab>, Vec<Dab>) {
    let mut g = crate::dynamics::DabGenerator::new(b, 1.0);
    let (mut dabs, mut duals) = (Vec::new(), Vec::new());
    g.push(pts, &mut dabs, &mut duals);
    g.finish(&mut dabs, &mut duals);
    (dabs, duals)
}

/// A Scatter amount far beyond the 1000 % maximum (or non-finite), on the primary tip or the
/// Dual Brush, used to push dab centres to infinity and overflow the dab rectangle (#977). The
/// renderer caps it at the maximum, so dabs stay finite and within reach, and painting works at
/// every bit depth.
#[test]
fn huge_scatter_is_capped_and_renders_at_every_depth() {
    let pts = line(10.0, 40.0, 10.0);
    let with = |j: f32| BrushSettings {
        size: 20.0,
        scattering: Scattering { enabled: true, scatter: Dynamic::jitter(j), both_axes: true, count: 4, ..Default::default() },
        dual_brush: DualBrush { enabled: true, size: 6.0, scatter: j, both_axes: true, ..Default::default() },
        ..brush()
    };
    let capped = all_dabs(&with(MAX_SCATTER), &pts);
    // Primary reach: MAX_SCATTER radii of 10 px; dual reach: MAX_SCATTER radii of 3 px.
    let near = |ds: &[Dab], r: f64| ds.iter().all(|d| (d.center.x - 25.0).abs() <= 15.0 + r && (d.center.y - 10.0).abs() <= r);
    assert!(near(&capped.0, f64::from(MAX_SCATTER) * 10.0) && near(&capped.1, f64::from(MAX_SCATTER) * 3.0));
    for j in [MAX_SCATTER + 0.01, 1e6, 1e38, f32::MAX, f32::INFINITY] {
        let b = with(j);
        assert_eq!(all_dabs(&b, &pts), capped, "scatter {j} paints like the maximum");
        let ctx = BrushContext::new(&b);
        for d in &capped.0 {
            let r = ctx.dab_rect(d, false);
            // A 20 px soft tip reaches about 1.6 radii (see `tip_reach`).
            let side = 2 * (crate::tip_reach(10.0, b.hardness).ceil() as u32 + 1) + 2;
            assert!(!r.is_empty() && r.width() <= side && r.height() <= side, "{r:?} vs {side}");
        }
        for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
            let damage = render_stroke(&mut s, &b, &pts, None, false, 1.0);
            assert!(!damage.is_empty() && damage.x0 > -200 && damage.x1 < 250, "scatter {j} at {sample:?}: {damage:?}");
        }
    }
    // A NaN amount scatters nothing, as a zero amount does.
    let none = all_dabs(&with(0.0), &pts);
    assert_eq!(all_dabs(&with(f32::NAN), &pts), none);
    assert!(none.0.iter().all(|d| d.center.y == 10.0));
}

/// Control: an ordinary Scatter amount above 100 % still scatters, unchanged by the cap (#977).
#[test]
fn ordinary_scatter_is_unchanged_by_the_cap() {
    let b = BrushSettings {
        size: 20.0,
        scattering: Scattering { enabled: true, scatter: Dynamic::jitter(2.0), both_axes: true, count: 3, ..Default::default() },
        dual_brush: DualBrush { enabled: true, size: 6.0, scatter: 1.5, both_axes: true, ..Default::default() },
        ..brush()
    };
    assert_eq!(b.bounded_for_render(), b);
    let (dabs, duals) = all_dabs(&b, &line(10.0, 200.0, 50.0));
    assert!(dabs.iter().any(|d| (d.center.y - 50.0).abs() > 10.0) && dabs.iter().all(|d| (d.center.y - 50.0).abs() <= 20.0));
    assert!(duals.iter().any(|d| (d.center.y - 50.0).abs() > 1.0) && duals.iter().all(|d| (d.center.y - 50.0).abs() <= 4.5));
}

/// The dab rectangle of a hostile centre (non-finite or beyond `i32`), from a direct caller of the
/// public API, saturates instead of overflowing (#977).
#[test]
fn dab_rect_of_a_far_or_non_finite_centre_does_not_overflow() {
    let ctx = BrushContext::new(&brush());
    for c in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 1e300, -1e300, f64::from(i32::MAX), f64::from(i32::MIN)] {
        let d = Dab::round(Point::new(c, c), 10.0, 1.0);
        for r in [ctx.dab_rect(&d, false), ctx.dab_rect(&d, true), crate::retouch::dab_rect(&d)] {
            assert!(r.x0 <= r.x1 && r.y0 <= r.y1, "centre {c}: {r:?}");
        }
    }
    let huge = Dab::round(Point::new(5.0, 5.0), f32::INFINITY, 1.0);
    let r = crate::retouch::dab_rect(&huge);
    assert!(r.x0 <= r.x1 && r.y0 <= r.y1, "{r:?}");
    // A sampled tip's row ends at `i32::MAX`, short of the pixels its loop works out together.
    let tip = GrayTile::from_fn(1, 1, |_, _| 0.5);
    let sampled = BrushContext::new(&BrushSettings { tip: TipShape::Sampled(tip).into(), ..brush() });
    let far = sampled.footprint(&Dab::round(Point::new(f64::from(i32::MAX - 1), 0.5), 2.0, 1.0), 0);
    assert_eq!(far.rect.x1, i32::MAX);
}

/// Alpha down from a horizontal line at `y = 100.5` on an f32 surface, one value per pixel row.
fn cross_section(b: &BrushSettings, pts: &[StrokePoint], x: i32) -> Vec<f32> {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    render_stroke(&mut s, b, pts, None, false, 1.0);
    (100..170).map(|y| s.rgba(x, y)[3]).collect()
}

/// Rows from where the profile drops below 90 % to where it drops below 10 %.
fn soft_edge_width(profile: &[f32]) -> usize {
    let below = |v: f32| profile.iter().position(|a| *a < v).unwrap_or(profile.len());
    below(0.1).saturating_sub(below(0.9))
}

#[test]
fn a_soft_stroke_keeps_most_of_its_tips_softness() {
    // The default brush (10 % spacing), 100 px, hardness 0. Overlapping dabs build up (Flow); a
    // Gaussian-like tip keeps most of its area faint, so the stroke keeps about two thirds of the
    // tip's soft edge (half with the old smoothstep falloff).
    let b = BrushSettings { size: 100.0, hardness: 0.0, pressure_size: false, ..Default::default() };
    let stroke = cross_section(&b, &line(0.0, 400.0, 100.5), 200);
    let dab = cross_section(&b, &[StrokePoint::new(200.5, 100.5, 1.0)], 200);
    let (s, d) = (soft_edge_width(&stroke), soft_edge_width(&dab));
    assert!(d >= 20 && s * 100 >= d * 65, "stroke soft edge {s} px vs tip {d} px");
}

#[test]
fn a_tiny_dabs_coverage_does_not_depend_on_where_it_lands_in_a_pixel() {
    let total = |x: f64, y: f64| {
        let b = BrushSettings { size: 1.0, hardness: 1.0, pressure_size: false, ..Default::default() };
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
        render_stroke(&mut s, &b, &[StrokePoint::new(x, y, 1.0)], None, false, 1.0);
        (0..10).flat_map(|py| (0..10).map(move |px| (px, py))).map(|(px, py)| s.rgba(px, py)[3]).sum::<f32>()
    };
    let sums: Vec<f32> = [(5.5, 5.5), (5.75, 5.5), (5.0, 5.0), (5.3, 5.8)].iter().map(|&(x, y)| total(x, y)).collect();
    let (lo, hi) = sums.iter().fold((f32::MAX, 0.0f32), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    assert!(hi - lo < 0.03 * hi, "total coverage by sub-pixel position: {sums:?}");
}

#[test]
fn the_tip_matches_photoshops_measured_dabs() {
    use crate::tip_falloff;
    // Photoshop 27.11, single 40 px dabs (R = 20): mean alpha over rings 0.1 R wide starting at
    // the given fraction of the radius (area-weighted, as measured).
    let measured: [(f32, [(f32, f32); 4]); 3] = [
        (0.0, [(0.2, 0.861), (0.5, 0.509), (0.9, 0.129), (1.2, 0.027)]),
        (0.5, [(0.6, 0.97), (0.8, 0.561), (1.0, 0.135), (1.2, 0.012)]),
        (1.0, [(0.8, 1.0), (0.9, 0.821), (1.2, 0.0), (1.3, 0.0)]),
    ];
    for (h, rings) in measured {
        for (lo, want) in rings {
            let (mut sum, mut area) = (0.0, 0.0);
            for k in 0..64 {
                let r = (lo + 0.1 * (k as f32 + 0.5) / 64.0) * 20.0;
                sum += tip_falloff(r, 20.0, h) * r;
                area += r;
            }
            let got = sum / area;
            assert!((got - want).abs() < 0.05, "hardness {h} ring at {lo} R: {got} vs {want}");
        }
    }
    assert_eq!(tip_falloff(0.0, 10.0, 0.0), 1.0);
    assert_eq!(tip_falloff(4.0, 10.0, 0.5), 1.0, "inside the hard core");
    let v: Vec<f32> = (0..=40).map(|i| tip_falloff(i as f32 * 0.5, 10.0, 0.0)).collect();
    assert!(v.windows(2).all(|w| w[1] <= w[0]), "{v:?}");
    assert_eq!(tip_falloff(crate::tip_reach(10.0, 0.0) * 4.0, 10.0, 0.0), 0.0, "far past the reach");
}

#[test]
fn half_coverage_radius_is_the_tips_50_percent_contour() {
    use crate::{half_coverage_radius, tip_falloff};
    // The Normal Brush Tip cursor ring (#2744): where the soft falloff crosses 50 %.
    for h in [0.0, 0.25, 0.5, 0.75, 0.99] {
        let d = half_coverage_radius(10.5, h);
        assert!((tip_falloff(d, 10.5, h) - 0.5).abs() < 1e-3, "hardness {h}: ring at {d}");
    }
    // A hard tip's ring is its edge.
    assert!((half_coverage_radius(10.5, 1.0) - 10.5).abs() < 0.5);
    assert!(half_coverage_radius(10.5, f32::NAN).is_finite());
}

/// A soft, low-flow stroke (the banding case) on a white `fmt` surface, and its first channel.
fn soft_low_flow(fmt: PixelFormat) -> Surface {
    let mut s = Surface::with_default(fmt, &[1.0, 1.0, 1.0, 1.0]);
    let b = BrushSettings { size: 120.0, hardness: 0.0, flow: 0.05, opacity: 0.3, color: [0.0, 0.0, 0.0, 1.0], pressure_size: false, ..Default::default() };
    render_stroke(&mut s, &b, &line(0.0, 300.0, 100.0), None, false, 1.0);
    s
}

/// Largest error, in 8-bit levels, of `got`'s row averages against `want`'s (red channel). Along a
/// straight horizontal stroke every pixel of a row has the same true value, so plain rounding
/// gives the whole row one wrong level (a band) while dithering keeps the row's average true.
fn worst_row_error(got: &Surface, want: &Surface) -> f32 {
    let mut worst = 0.0f32;
    for y in 30..170 {
        let (mut g, mut w) = (0.0, 0.0);
        for x in 100..200 {
            g += got.rgba(x, y)[0];
            w += want.rgba(x, y)[0];
        }
        worst = worst.max((g - w).abs() / 100.0 * 255.0);
    }
    worst
}

#[test]
fn an_8bit_soft_stroke_is_dithered_instead_of_banded() {
    let reference = soft_low_flow(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    let eight = soft_low_flow(PixelFormat::RGBA8);
    let err = worst_row_error(&eight, &reference);
    assert!(err < 0.15, "row averages are {err} levels off the float render");
}

/// `strokes` soft, low-opacity strokes along the same line on a white `fmt` surface, each with its
/// own seed (as the commands derive one from each stroke's points).
fn overlapping_soft_strokes(fmt: PixelFormat, strokes: u64) -> Surface {
    let mut s = Surface::with_default(fmt, &[1.0, 1.0, 1.0, 1.0]);
    for seed in 1..=strokes {
        let b = BrushSettings { size: 120.0, hardness: 0.0, opacity: 0.1, color: [0.0, 0.0, 0.0, 1.0], pressure_size: false, seed, ..Default::default() };
        render_stroke(&mut s, &b, &line(0.0, 300.0, 100.0), None, false, 1.0);
    }
    s
}

/// Largest root-mean-square difference, in 8-bit levels, of one of `got`'s rows from `want`'s
/// (channel `ch`): the grain a row shows on top of the true value.
fn worst_row_grain(got: &Surface, want: &Surface, ch: usize) -> f32 {
    let mut worst = 0.0f32;
    for y in 30..170 {
        let mut sq = 0.0;
        for x in 100..200 {
            let d = (got.rgba(x, y)[ch] - want.rgba(x, y)[ch]) * 255.0;
            sq += d * d;
        }
        worst = worst.max((sq / 100.0).sqrt());
    }
    worst
}

/// #9156: the dither's noise was the same for every stroke, so each overlapping stroke rounded
/// the same pixels up and the same pixels down, and the strokes built up a fixed grain.
#[test]
fn overlapping_8bit_soft_strokes_do_not_build_up_grain() {
    let reference = overlapping_soft_strokes(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true), 40);
    let eight = overlapping_soft_strokes(PixelFormat::RGBA8, 40);
    // Rounding each stroke independently leaves noise that levels off near 2 levels (RMS) and keeps
    // every row's average true; one pattern for all strokes grew past 8 levels and drifted by 1.5.
    let grain = worst_row_grain(&eight, &reference, 0);
    assert!(grain < 3.0, "rows are {grain} levels (RMS) off the float render");
    let err = worst_row_error(&eight, &reference);
    assert!(err < 0.6, "row averages are {err} levels off the float render");
}

/// The Eraser's soft strokes are dithered too (#9156), in the alpha they leave.
#[test]
fn overlapping_8bit_soft_erases_do_not_build_up_grain() {
    let erase = |fmt: PixelFormat| {
        let mut s = Surface::with_default(fmt, &[0.0, 0.0, 0.0, 1.0]);
        for seed in 1..=40 {
            let b = BrushSettings { size: 120.0, hardness: 0.0, opacity: 0.1, erase: true, pressure_size: false, seed, ..Default::default() };
            render_stroke(&mut s, &b, &line(0.0, 300.0, 100.0), None, false, 1.0);
        }
        s
    };
    let reference = erase(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    let eight = erase(PixelFormat::RGBA8);
    let grain = worst_row_grain(&eight, &reference, 3);
    assert!(grain < 3.0, "alpha rows are {grain} levels (RMS) off the float render");
}

#[test]
fn dithering_never_moves_an_exact_colour_or_an_untouched_pixel() {
    let mut s = Surface::with_default(PixelFormat::RGBA8, &[1.0, 1.0, 1.0, 1.0]);
    let b = BrushSettings { size: 20.0, hardness: 1.0, color: [0.2, 0.4, 0.6, 1.0], pressure_size: false, ..Default::default() };
    render_stroke(&mut s, &b, &line(10.0, 90.0, 50.0), None, false, 1.0);
    let q = |v: f32| (v * 255.0).round() as i32;
    for x in 15..85 {
        let p = s.rgba(x, 50);
        assert_eq!((q(p[0]), q(p[1]), q(p[2])), (q(0.2), q(0.4), q(0.6)), "solid paint at x {x}: {p:?}");
    }
    assert_eq!(s.rgba(50, 5), [1.0, 1.0, 1.0, 1.0], "far from the stroke: untouched");
}

#[test]
fn an_aliased_stroke_at_partial_opacity_is_one_flat_colour() {
    // 30% of red 219/41/61 over white lands between 8-bit levels (244.2, 190.7, 196.8); dithering
    // used to scatter the Pencil's line over several neighbouring levels.
    let mut s = Surface::with_default(PixelFormat::RGBA8, &[1.0, 1.0, 1.0, 1.0]);
    let color = [219.0 / 255.0, 41.0 / 255.0, 61.0 / 255.0, 1.0];
    let b = BrushSettings { size: 1.0, aliased: true, opacity: 0.3, color, pressure_size: false, ..Default::default() };
    render_stroke(&mut s, &b, &line(2.0, 60.0, 5.0), None, false, 1.0);
    let first = s.rgba(3, 5);
    assert_ne!(first, [1.0, 1.0, 1.0, 1.0], "the line was painted");
    for x in 3..60 {
        assert_eq!(s.rgba(x, 5), first, "pixel {x} of the Pencil line");
    }
}

/// Large tips rasterize, accumulate and composite in parallel (rows of a dab, tiles of a stroke);
/// the pixels are the ones the serial path gives, with 8-bit dithering, a selection, Dissolve and
/// per-dab colour included.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn large_tips_render_the_same_in_parallel_and_serially() {
    let mut sel = Surface::new(PixelFormat::GRAY8);
    sel.fill_rect(Rect::new(0, 0, 900, 700), &[1.0]);
    sel.fill_rect(Rect::new(300, 0, 400, 700), &[0.0]);
    let strokes: Vec<(BrushSettings, Vec<StrokePoint>)> = vec![
        (BrushSettings { size: 700.0, hardness: 0.0, flow: 0.6, color: [0.9, 0.2, 0.1, 1.0], ..brush() }, line(200.0, 700.0, 350.0)),
        (
            BrushSettings { size: 420.0, hardness: 1.0, opacity: 0.5, mode: BlendMode::Dissolve, color: [0.1, 0.5, 0.9, 1.0], ..brush() },
            line(150.0, 750.0, 300.0),
        ),
        (
            BrushSettings {
                size: 500.0,
                hardness: 0.3,
                color_dynamics: ColorDynamics { enabled: true, hue_jitter: 0.5, per_tip: true, ..Default::default() },
                color: [0.2, 0.8, 0.3, 1.0],
                ..brush()
            },
            line(100.0, 800.0, 400.0),
        ),
    ];
    let render = |parallel_from: usize| -> Vec<Vec<f32>> {
        crate::render::set_parallel_min_pixels(parallel_from);
        strokes
            .iter()
            .map(|(b, pts)| {
                let mut s = Surface::new(PixelFormat::RGBA8);
                s.fill_rect(Rect::new(0, 0, 900, 700), &[0.5, 0.5, 0.5, 1.0]);
                let (mut with_sel, mut plain) = (s.clone(), s);
                render_stroke(&mut with_sel, b, pts, Some(&sel), false, 1.0);
                render_stroke(&mut plain, b, pts, None, false, 1.0);
                let mut px = with_sel.read_region(Rect::new(0, 0, 900, 700));
                px.extend(plain.read_region(Rect::new(0, 0, 900, 700)));
                px
            })
            .collect()
    };
    // The threshold is process-wide: put the default back however the test ends, a panic
    // inside a render included.
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::render::set_parallel_min_pixels(crate::render::DEFAULT_PARALLEL_MIN_PIXELS);
        }
    }
    let _restore = Restore;
    let parallel = render(0);
    let serial = render(usize::MAX);
    for (i, (p, s)) in parallel.iter().zip(&serial).enumerate() {
        assert_eq!(p.len(), s.len());
        let diff = p.iter().zip(s).filter(|(a, b)| a != b).count();
        assert_eq!(diff, 0, "stroke {i}: {diff} pixels differ between the parallel and the serial render");
        assert!(p.iter().any(|v| (*v - 0.5).abs() > 0.1), "stroke {i} painted something");
    }
}

/// The general loop (sampled tips, per-tip textures) paints the same pixels on the thread pool
/// and serially, at 8-bit, 16-bit and float depth.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn general_loop_strokes_render_the_same_in_parallel_and_serially_at_every_depth() {
    let tip = GrayTile::from_fn(16, 16, |x, y| if (x + y) % 3 == 0 { 1.0 } else { 0.4 });
    let mut textured = BrushSettings { size: 120.0, hardness: 0.3, ..brush() };
    textured.texture = Texture { enabled: true, pattern: Pattern::Tile(tip.clone()), each_tip: true, ..Default::default() };
    let strokes = [BrushSettings { size: 120.0, tip: TipShape::Sampled(tip).into(), color: [0.9, 0.2, 0.1, 1.0], ..brush() }, textured];
    let full = Rect::new(0, 0, 400, 200);
    let formats = [PixelFormat::RGBA8, PixelFormat::RGBA8.with_sample(SampleType::U16), PixelFormat::RGBA32F];
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::render::set_parallel_min_pixels(crate::render::DEFAULT_PARALLEL_MIN_PIXELS);
        }
    }
    let _restore = Restore;
    for fmt in formats {
        for (i, b) in strokes.iter().enumerate() {
            let render = |parallel_from: usize| -> Vec<f32> {
                crate::render::set_parallel_min_pixels(parallel_from);
                let mut s = Surface::new(fmt);
                s.fill_rect(full, &[0.5, 0.5, 0.5, 1.0]);
                render_stroke(&mut s, b, &line(80.0, 320.0, 100.0), None, false, 1.0);
                s.read_region(full)
            };
            let parallel = render(0);
            let serial = render(usize::MAX);
            assert_eq!(parallel.len(), serial.len());
            let diff = parallel.iter().zip(&serial).filter(|(a, b)| a.to_bits() != b.to_bits()).count();
            assert_eq!(diff, 0, "stroke {i} at {fmt:?}: {diff} pixels differ between the parallel and the serial render");
            // Colour channels only: the opaque background's alpha (1.0) is always 0.5 away from 0.5.
            assert!(parallel.as_chunks::<4>().0.iter().any(|px| px[..3].iter().any(|v| (*v - 0.5).abs() > 0.1)), "stroke {i} at {fmt:?} painted something");
        }
    }
}

/// A CMYK document with its own profile: blend modes other than Normal convert each pixel through
/// that profile, which is active per thread, so a stroke composited in parallel gives the pixels the
/// serial path gives (the workers enter the caller's CMYK space too).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_parallel_composite_converts_through_the_documents_cmyk_profile() {
    use craft_cms::synth::{CmykParams, cmyk_profile};
    use photocraft_color::convert::{CmykSpace, with_cmyk_space};
    let profile =
        cmyk_profile(&CmykParams { description: "Brush Test CMYK".into(), tvi: [0.26, 0.26, 0.26, 0.3], grid_a2b: 5, grid_b2a: 9, ..Default::default() })
            .unwrap();
    let bytes = profile.to_bytes();
    let Some(space) = CmykSpace::for_profile(Some(&bytes)) else { panic!("the synthetic profile is a CMYK space") };
    let fmt = PixelFormat::new(ColorMode::Cmyk, SampleType::U16, true);
    // A 40 px Multiply line over 1100 px dirties more than 16 tiles: the composite's batch is
    // worth the threads at the default threshold, and always at threshold 0.
    let b = BrushSettings { size: 40.0, hardness: 0.5, mode: BlendMode::Multiply, color: [0.2, 0.4, 0.9, 1.0], ..brush() };
    let pts = line(40.0, 1140.0, 60.0);
    let full = Rect::new(0, 0, 1200, 120);
    let render = |parallel_from: usize| -> Vec<f32> {
        crate::render::set_parallel_min_pixels(parallel_from);
        let mut s = Surface::new(fmt);
        s.fill_rect(full, &[0.1, 0.5, 0.3, 0.05, 1.0]);
        with_cmyk_space(Some(&space), || render_stroke(&mut s, &b, &pts, None, false, 1.0));
        s.read_region(full)
    };
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::render::set_parallel_min_pixels(crate::render::DEFAULT_PARALLEL_MIN_PIXELS);
        }
    }
    let _restore = Restore;
    let parallel = render(0);
    let serial = render(usize::MAX);
    let diff = parallel.iter().zip(&serial).filter(|(a, b)| a != b).count();
    assert_eq!(diff, 0, "{diff} samples differ between the parallel and the serial composite in a profiled CMYK document");
    assert!(serial.chunks(5).any(|p| (p[1] - 0.5).abs() > 0.05), "the stroke painted something");
}

/// Photoshop (measured): a 100 px brush with a 20 px Dual Brush tip resized to 50 / 2 / 1 px has a
/// 10 / 0.4 / 0.2 px dual tip, unrounded and with no floor, and back at 100 px it is 20 px again; past
/// 5000 px the dual tip is capped there and the proportion is lost (#4809).
#[test]
fn resizing_scales_the_dual_tip_like_photoshop() {
    let mut b = BrushSettings { size: 100.0, ..brush() };
    b.dual_brush.enabled = true;
    b.dual_brush.size = 20.0;
    for (main, dual) in [(50.0, 10.0), (2.0, 0.4), (1.0, 0.2), (100.0, 20.0), (240.0, 48.0), (100.0, 20.0)] {
        b.resize_with_dual_brush(main);
        assert_eq!(b.size, main);
        assert!((b.dual_brush.size - dual).abs() < 1e-4, "main {main}: dual {} != {dual}", b.dual_brush.size);
    }
    // The cap: 300 px at 100 px would be 15000 px at 5000 px; Photoshop stores 5000 and scales from it.
    b.dual_brush.size = 300.0;
    b.resize_with_dual_brush(MAX_BRUSH_SIZE);
    assert_eq!(b.dual_brush.size, MAX_BRUSH_SIZE);
    b.resize_with_dual_brush(100.0);
    assert_eq!(b.dual_brush.size, 100.0);
    // A sub-pixel dual tip renders at the renderer's smallest diameter.
    b.dual_brush.size = 20.0;
    b.resize_with_dual_brush(1.0);
    assert_eq!(b.bounded_for_render().dual_brush.size, 0.5);
}

#[test]
fn resizing_with_bad_sizes_leaves_the_dual_tip_alone() {
    let mut b = BrushSettings { size: 100.0, ..brush() };
    b.dual_brush.enabled = true;
    b.dual_brush.size = 20.0;
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -5.0] {
        b.size = 100.0;
        b.resize_with_dual_brush(bad);
        assert_eq!(b.dual_brush.size, 20.0, "{bad}");
    }
    for bad_dual in [f32::NAN, 0.0, -3.0] {
        b.size = 100.0;
        b.dual_brush.size = bad_dual;
        b.resize_with_dual_brush(50.0);
        assert_eq!(b.dual_brush.size.to_bits(), bad_dual.to_bits(), "a bad dual size {bad_dual} is left as it was");
    }
    // A disabled dual tip keeps its size.
    b.dual_brush = DualBrush { enabled: false, size: 20.0, ..Default::default() };
    b.size = 100.0;
    b.resize_with_dual_brush(50.0);
    assert_eq!(b.dual_brush.size, 20.0);
}

/// `touches` is true wherever `coverage_at` can be above 0, false only where it is 0 for sure.
#[test]
fn touches_covers_every_pixel_with_coverage() {
    let b = BrushSettings { size: 6.0, ..brush() };
    let mut r = StrokeRenderer::new(&b, None, 1.0);
    r.push(&line(100.0, 300.0, 200.0));
    r.finish();
    for y in (0..400).step_by(3) {
        for x in (0..500).step_by(3) {
            if r.coverage_at(x, y) > 0.0 {
                assert!(r.touches(Rect::new(x, y, x + 1, y + 1)), "({x}, {y})");
            }
        }
    }
    // Across the origin and tile edges (64 px): every pixel, both sides of each edge.
    let mut o = StrokeRenderer::new(&b, None, 1.0);
    o.push(&[StrokePoint::new(-70.0, -70.0, 1.0), StrokePoint::new(70.0, 70.0, 1.0)]);
    o.finish();
    for y in -140..140 {
        for x in -140..140 {
            if o.coverage_at(x, y) > 0.0 {
                assert!(o.touches(Rect::new(x, y, x + 1, y + 1)), "({x}, {y})");
            }
        }
    }
    assert!(!o.touches(Rect::new(-128, 64, -64, 128)), "a tile the diagonal misses");
    assert!(!o.touches(Rect::new(-200, -200, -128, -128)), "ends exactly at a tile edge");
    assert!(o.touches(Rect::new(-200, -200, -127, -127)), "one pixel into the next tile");
    assert!(r.touches(Rect::new(150, 199, 151, 201)));
    assert!(!r.touches(Rect::new(0, 0, 50, 50)), "far from the stroke");
    assert!(!r.touches(Rect::new(400, 400, 400, 400)), "empty");
    assert!(r.touches(Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX)), "huge, without a huge scan");
    assert!(!r.touches(Rect::new(1_000_000, 1_000_000, i32::MAX, i32::MAX)));
}

/// The sharpest turn, in degrees, between consecutive dab-to-dab steps.
fn sharpest_turn(dabs: &[Dab]) -> f64 {
    let steps: Vec<(f64, f64)> =
        dabs.windows(2).map(|w| (w[1].center.x - w[0].center.x, w[1].center.y - w[0].center.y)).filter(|(x, y)| x.hypot(*y) > 1e-6).collect();
    steps.windows(2).map(|w| (w[0].0 * w[1].1 - w[0].1 * w[1].0).atan2(w[0].0 * w[1].0 + w[0].1 * w[1].1).abs().to_degrees()).fold(0.0, f64::max)
}

/// A fast circle the pointer reported only 12 times (8 ms apart, 30° per sample).
fn fast_circle() -> Vec<StrokePoint> {
    sparse_circle(8.0)
}

/// A circle the pointer reported only 12 times, `ms` apart (30°, 41 px per sample).
fn sparse_circle(ms: f64) -> Vec<StrokePoint> {
    (0..=12)
        .map(|i| {
            let a = f64::from(i) * std::f64::consts::TAU / 12.0;
            StrokePoint { time: f64::from(i) * ms, ..StrokePoint::new(100.0 + 80.0 * a.cos(), 100.0 + 80.0 * a.sin(), 1.0) }
        })
        .collect()
}

/// `pts`, then the pointer held still at the last one for a second (the canvas repeats a held
/// pointer's point every frame), so Stroke Catch-Up can bring the lagging brush in (#11888).
fn held(mut pts: Vec<StrokePoint>) -> Vec<StrokePoint> {
    let last = *pts.last().expect("a point");
    pts.extend((1..=60).map(|i| StrokePoint { time: last.time + f64::from(i) * 16.0, ..last }));
    pts
}

#[test]
fn smoothing_rounds_the_corners_of_a_fast_stroke_where_it_keeps_turning() {
    // #2138: with Smoothing ticked, a fast curve is drawn as a curve, not a polygon through the
    // pointer samples. Unticked, the samples are still joined by straight lines. Above 0 % the
    // smoothed path is rounded where it keeps turning one way, as in the reference application,
    // and a zigzag, turning left and right in turn, keeps its corners.
    let b = |enabled, amount, catch_up_on_end| BrushSettings {
        size: 10.0,
        spacing: 0.1,
        smoothing: Smoothing { enabled, amount, catch_up_on_end, ..Default::default() },
        ..brush()
    };
    let polygon = sharpest_turn(&dabs_of(&b(false, 0.0, true), &fast_circle()));
    assert!(polygon > 25.0, "smoothing off keeps the corners ({polygon:.1}°)");
    let zigzag: Vec<StrokePoint> =
        (0..=8).map(|i| StrokePoint { time: f64::from(i) * 16.0, ..StrokePoint::new(f64::from(i) * 40.0, if i % 2 == 0 { 0.0 } else { 60.0 }, 1.0) }).collect();
    for amount in [0.05, 0.2] {
        let round = sharpest_turn(&dabs_of(&b(true, amount, false), &held(sparse_circle(50.0))));
        assert!(round < 8.0, "Smoothing {amount}: the circle is rounded ({round:.1}°)");
        let corners = sharpest_turn(&dabs_of(&b(true, amount, false), &zigzag));
        assert!(corners > 20.0, "Smoothing {amount}: the zigzag keeps its corners ({corners:.1}°)");
    }
    {
        let amount = 0.0;
        // Without the end catch-up, which jumps straight to the last pointer position. Samples
        // 41 px apart, 50 ms; then the pointer holds still.
        let d = dabs_of(&b(true, amount, false), &held(sparse_circle(50.0)));
        // Net angle about the circle centre (100, 100), unwrapped per step.
        let swept: f64 = d
            .windows(2)
            .map(|w| {
                let at = |c: &Dab| (c.center.y - 100.0).atan2(c.center.x - 100.0);
                let step = at(&w[1]) - at(&w[0]);
                if step > std::f64::consts::PI {
                    step - std::f64::consts::TAU
                } else if step < -std::f64::consts::PI {
                    step + std::f64::consts::TAU
                } else {
                    step
                }
            })
            .sum::<f64>()
            .abs();
        assert!(swept > std::f64::consts::PI, "Smoothing {amount}: the stroke sweeps only {:.0}° of the circle", swept.to_degrees());
        let turn = sharpest_turn(&d);
        assert!(turn < 6.0, "Smoothing {amount}: the sharpest turn between dabs is {turn:.1}°");
        // With it, the stroke still ends at the last pointer position.
        let (end, last) = (dabs_of(&b(true, amount, true), &fast_circle()).last().map(|d| d.center), fast_circle()[12]);
        assert!(end.is_some_and(|c| (c.x - last.x).hypot(c.y - last.y) < 1.0), "Smoothing {amount}: ends at {end:?}");
    }
}

#[test]
fn rounded_corners_keep_a_straight_stroke_straight_and_evenly_spaced() {
    let pts: Vec<_> = (0..=10).map(|i| StrokePoint { time: f64::from(i) * 8.0, ..StrokePoint::new(f64::from(i) * 20.0, 50.0, 1.0) }).collect();
    let on = BrushSettings { size: 10.0, spacing: 0.25, smoothing: Smoothing { amount: 0.0, ..Default::default() }, ..brush() };
    let d = dabs_of(&on, &pts);
    assert!(d.iter().all(|d| (d.center.y - 50.0).abs() < 1e-4), "dabs stay on the line");
    let gaps: Vec<f64> = d.windows(2).map(|w| w[1].center.x - w[0].center.x).collect();
    assert!(gaps.iter().all(|g| (g - 2.5).abs() < 1e-6), "spacing is kept: {gaps:?}");
    assert!((d.last().map_or(0.0, |d| d.center.x) - 200.0).abs() < 2.5, "reaches the end");
}

#[test]
fn rounded_corners_run_one_sample_behind_a_moving_pointer_and_catch_up_when_it_holds_or_lifts() {
    // The arc into the newest sample waits for the sample after it, which decides its heading
    // (#2138). While the pointer moves, the stroke is drawn one sample behind it, on top of
    // Smoothing's own lag (none here, at 0 %). The brush tools hide that by previewing the
    // waiting arc as their tail; the tools that can't preview a tail (Dodge, Burn, Sponge, Blur,
    // Sharpen, Smudge) show it. A held pointer (its point repeated) and lifting the pen (finish)
    // each draw the waiting arc at once. The three are checked apart.
    let b = BrushSettings { size: 10.0, spacing: 0.1, smoothing: Smoothing { amount: 0.0, ..Default::default() }, ..brush() };
    let pts = fast_circle();
    let reaches = |d: &[Dab], p: &StrokePoint| d.iter().any(|d| (d.center.x - p.x).hypot(d.center.y - p.y) < 1.5);
    let new = || (crate::dynamics::DabGenerator::new(&b, 1.0), Vec::new(), Vec::new());

    // Moving: each new sample draws up to the one before it, not to itself (the 12th closes the
    // circle on the first, which is drawn already).
    let (mut g, mut d, mut dual) = new();
    for (k, p) in pts.iter().enumerate() {
        g.push(std::slice::from_ref(p), &mut d, &mut dual);
        if (2..12).contains(&k) {
            assert!(reaches(&d, &pts[k - 1]), "moving: sample {} is drawn once sample {k} arrives", k - 1);
            assert!(!reaches(&d, p), "moving: sample {k} waits for the next one");
        }
    }

    // Held: the same point again, later, draws the waiting arc.
    let (mut g, mut d, mut dual) = new();
    g.push(&pts[..=6], &mut d, &mut dual);
    assert!(!reaches(&d, &pts[6]), "held: not drawn before the pointer holds");
    g.push(&[StrokePoint { time: pts[6].time + 16.0, ..pts[6] }], &mut d, &mut dual);
    assert!(reaches(&d, &pts[6]), "held: a repeated point draws the arc into it");

    // Lifted: finish draws the last arc, and the stroke is the one the commit paints. (Up to
    // sample 11: the 12th lands on the first, which is drawn already.)
    let part = &pts[..12];
    let (mut g, mut d, mut dual) = new();
    g.push(part, &mut d, &mut dual);
    assert!(!reaches(&d, &part[11]), "lifted: the last arc waits until the pen lifts");
    g.finish(&mut d, &mut dual);
    assert!(reaches(&d, &part[11]), "lifted: finish draws the last arc");
    assert_eq!(d, dabs_of(&b, part), "lifted: live and committed dabs are the same");
}

#[test]
fn rounded_corners_are_the_same_however_the_points_arrive() {
    // The live stroke feeds points in frame-sized batches; the commit feeds them all at once.
    let b = BrushSettings { size: 10.0, spacing: 0.1, smoothing: Smoothing { amount: 0.0, ..Default::default() }, ..brush() };
    let pts = fast_circle();
    let whole = dabs_of(&b, &pts);
    for chunk in [1, 2, 5] {
        let mut g = crate::dynamics::DabGenerator::new(&b, 1.0);
        let (mut d, mut dual) = (Vec::new(), Vec::new());
        for c in pts.chunks(chunk) {
            g.push(c, &mut d, &mut dual);
        }
        g.finish(&mut d, &mut dual);
        assert_eq!(d.len(), whole.len(), "chunks of {chunk}");
        assert!(d.iter().zip(&whole).all(|(a, b)| a.center == b.center), "chunks of {chunk}");
    }
}

#[test]
fn rounded_corners_do_not_replay_a_long_build_up_pause() {
    // A long pause between two samples on a turn is one gap, which the airbrush's stalled-backlog
    // guard drops, not many arc pieces that each replay their share of it as Build-up dabs.
    let pts = [
        StrokePoint { time: 0.0, ..StrokePoint::new(0.0, 0.0, 1.0) },
        StrokePoint { time: 8.0, ..StrokePoint::new(60.0, 0.0, 1.0) },
        StrokePoint { time: 60_000.0, ..StrokePoint::new(60.0, 60.0, 1.0) },
    ];
    let b = |smooth| BrushSettings {
        size: 10.0,
        spacing: 0.25,
        build_up: true,
        build_up_rate: 20.0,
        smoothing: Smoothing { enabled: smooth, amount: 0.0, ..Default::default() },
        ..brush()
    };
    let (off, on) = (dabs_of(&b(false), &pts).len(), dabs_of(&b(true), &pts).len());
    assert!(on < off * 2, "smoothing on: {on} dabs, off: {off}");
}

#[test]
fn build_up_accumulates_on_a_smoothed_hold() {
    let b = |build_up| BrushSettings {
        build_up,
        build_up_rate: 20.0,
        flow: 0.05,
        size: 20.0,
        hardness: 1.0,
        smoothing: Smoothing { enabled: true, amount: 0.0, catch_up: true, ..Default::default() },
        ..brush()
    };
    let mut a = StrokePoint::new(50.0, 50.0, 1.0);
    a.time = 0.0;
    let z = StrokePoint { time: 2000.0, ..a };
    let (on, off) = (dabs_of(&b(true), &[a, z]).len(), dabs_of(&b(false), &[a, z]).len());
    assert!(on > off, "smoothed hold: build-up on {on} dabs, off {off}");
}

#[test]
fn rounded_corners_survive_hostile_points() {
    let b = BrushSettings { size: 10.0, spacing: 0.1, smoothing: Smoothing { amount: 0.0, ..Default::default() }, ..brush() };
    let pts = [
        StrokePoint::new(0.0, 0.0, 1.0),
        StrokePoint::new(f64::NAN, 5.0, 1.0),
        StrokePoint::new(1e300, -1e300, 1.0),
        StrokePoint::new(f64::INFINITY, 0.0, 1.0),
        StrokePoint::new(3.0, 3.0, 1.0),
        StrokePoint::new(3.0, 3.0, 1.0),
    ];
    let _ = dabs_of(&b, &pts);
}

#[test]
fn rounded_corners_settle_back_onto_a_straight_line() {
    // A sharp corner, then a long straight run sampled every 20 px: the arc's overshoot past the
    // corner dies out instead of swinging the line from side to side. At 0 % the corners are
    // still rounded but nothing lags, so this measures the curve alone: with any lag (#11888)
    // the brush cuts the corner and needs its own time to come back onto the line.
    let mut pts = vec![StrokePoint::new(0.0, 0.0, 1.0), StrokePoint::new(60.0, 0.0, 1.0)];
    pts.extend((1..=10).map(|i| StrokePoint::new(60.0, f64::from(i) * 20.0, 1.0)));
    let pts: Vec<_> = pts.into_iter().enumerate().map(|(i, p)| StrokePoint { time: i as f64 * 8.0, ..p }).collect();
    let b = BrushSettings { size: 10.0, spacing: 0.1, smoothing: Smoothing { amount: 0.0, ..Default::default() }, ..brush() };
    let d = dabs_of(&b, &pts);
    assert!(d.iter().any(|d| d.center.y >= 120.0), "the stroke reaches the straight tail");
    let off = |from: f64| d.iter().filter(|d| d.center.y >= from).map(|d| (d.center.x - 60.0).abs()).fold(0.0, f64::max);
    assert!(off(120.0) < 0.5, "the line is straight again after a few samples ({:.2} px off)", off(120.0));
}

#[test]
fn rounded_corners_bend_only_one_way_round_a_touchpad_circle() {
    // A fast circle drawn on a laptop touchpad, as the canvas recorded it: samples 6 to 16 ms and
    // 45 to 230 px apart, every one turning the same way. The stroke must too. Guessing the
    // heading at the newest sample put S-bends into the arcs, and the circle came out lumpy.
    let recorded = [
        (0.0, 459.0, 919.7),
        (6.2, 502.4, 792.2),
        (12.5, 620.5, 634.8),
        (28.9, 813.4, 467.6),
        (45.6, 1026.7, 361.0),
        (62.4, 1214.6, 319.6),
        (79.1, 1345.2, 345.1),
        (95.7, 1421.3, 418.5),
        (112.4, 1464.9, 549.3),
        (129.0, 1451.3, 722.8),
        (145.8, 1360.8, 911.2),
        (154.1, 1193.8, 1095.0),
        (162.3, 972.4, 1253.1),
        (178.9, 756.0, 1325.2),
        (195.6, 612.1, 1331.9),
        (212.3, 536.6, 1301.7),
    ];
    let pts: Vec<StrokePoint> = recorded.iter().map(|&(time, x, y)| StrokePoint { time, ..StrokePoint::new(x, y, 1.0) }).collect();
    for amount in [0.0, 0.05, 0.1, 0.5] {
        let b = BrushSettings { size: 10.0, spacing: 0.1, smoothing: Smoothing { amount, catch_up_on_end: false, ..Default::default() }, ..brush() };
        let d = dabs_of(&b, &pts);
        let steps: Vec<(f64, f64)> =
            d.windows(2).map(|w| (w[1].center.x - w[0].center.x, w[1].center.y - w[0].center.y)).filter(|(x, y)| x.hypot(*y) > 1e-6).collect();
        // The samples turn clockwise on screen (y down): a positive cross product.
        let against =
            steps.windows(2).map(|w| (w[0].0 * w[1].1 - w[0].1 * w[1].0).atan2(w[0].0 * w[1].0 + w[0].1 * w[1].1).to_degrees()).fold(0.0, |m: f64, t| m.min(t));
        let turned: f64 = steps.windows(2).map(|w| (w[0].0 * w[1].1 - w[0].1 * w[1].0).atan2(w[0].0 * w[1].0 + w[0].1 * w[1].1).to_degrees()).sum();
        assert!(steps.len() >= 3, "Smoothing {amount}: only {} dab steps drawn for the circle", steps.len());
        assert!(turned > 180.0, "Smoothing {amount}: the stroke turns only {turned:.0}° round the circle");
        assert!(against > -0.05, "Smoothing {amount}: a step turns {against:.2}° against the circle");
    }
}
