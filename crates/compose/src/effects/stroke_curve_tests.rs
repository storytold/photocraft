use photocraft_color::{BlendMode, Color, ColorMode, SampleType};
use photocraft_doc::{Document, Effect, FxCommon, FxPaint, Layer, StrokeFx, StrokePosition};
use photocraft_geom::{Rect, Size};

const SIDE: u32 = 200;
const CENTRE: (f32, f32) = (100.3, 100.6);

/// A red dot of radius `r`, anti-aliased by 16 × 16 supersampling as a hard round brush dab is,
/// on white, with a black stroke of `size` at `position` (none at 0).
fn dot(r: f32, size: f32, position: StrokePosition) -> Document {
    let mut doc = Document::with_background("Dot", Size::new(SIDE, SIDE), ColorMode::Rgb, SampleType::U16, Color::WHITE);
    let mut layer = Layer::raster("Dot", doc.pixel_format());
    let surface = layer.surface_mut().unwrap();
    const SS: u32 = 16;
    for y in 0..SIDE as i32 {
        for x in 0..SIDE as i32 {
            let hits = (0..SS * SS)
                .filter(|k| {
                    let (px, py) = (x as f32 + ((k % SS) as f32 + 0.5) / SS as f32, y as f32 + ((k / SS) as f32 + 0.5) / SS as f32);
                    (px - CENTRE.0).hypot(py - CENTRE.1) <= r
                })
                .count();
            if hits > 0 {
                surface.fill_rect(Rect::from_xywh(x, y, 1, 1), &[1.0, 0.0, 0.0, hits as f32 / (SS * SS) as f32]);
            }
        }
    }
    if size > 0.0 {
        layer.effects.items.push(Effect::Stroke(StrokeFx {
            common: FxCommon::new(BlendMode::Normal, 1.0),
            size,
            position,
            paint: FxPaint::Color(Color::BLACK),
            overprint: false,
            fill: Default::default(),
        }));
    }
    doc.layers.push(layer);
    doc
}

/// The largest difference, over the pixels within 1.5 px of the circle of radius `edge`, between
/// the coverage `ink` reads from the render and the coverage a perfectly round edge gives it (the
/// distance of the pixel's centre inside the circle + 1/2, clamped; outside it when `outward`).
fn worst_edge_error(doc: &Document, edge: f32, outward: bool, ink: impl Fn([f32; 4]) -> f32) -> f32 {
    let buf = crate::render(doc, doc.bounds());
    let mut worst = 0.0f32;
    for y in 0..SIDE as i32 {
        for x in 0..SIDE as i32 {
            let from_centre = (x as f32 + 0.5 - CENTRE.0).hypot(y as f32 + 0.5 - CENTRE.1);
            if (from_centre - edge).abs() < 1.5 {
                let inside = if outward { from_centre - edge } else { edge - from_centre };
                let ideal = (inside + 0.5).clamp(0.0, 1.0);
                worst = worst.max((ink(buf.get(x, y)) - ideal).abs());
            }
        }
    }
    worst
}

/// #15729: a stroke around an anti-aliased dot is as round as the dot's own edge: an outside
/// stroke's outer edge, narrow (the chamfer field) or wide (the exact one), and an inside stroke's
/// inner edge. Measuring every edge pixel as if its edge were axis-aligned, in the chamfer's
/// octagon, made those edges bump along the pixel steps, up to a few tenths of coverage off round.
#[test]
fn a_stroke_around_an_anti_aliased_dot_stays_round() {
    let r = 30.0;
    // Darkening of green: the red dot and the black stroke on white.
    let own = worst_edge_error(&dot(r, 0.0, StrokePosition::Outside), r, false, |p| 1.0 - p[1]);
    for size in [3.0, 10.0, 19.0, 25.0] {
        let outer = worst_edge_error(&dot(r, size, StrokePosition::Outside), r + size, false, |p| 1.0 - p[1]);
        assert!(outer <= own, "a {size} px outside stroke's outer edge is {outer} off round, the dot's own edge {own}");
    }
    for size in [3.0, 10.0] {
        // Darkening of red: the black stroke over the red dot.
        let inner = worst_edge_error(&dot(r, size, StrokePosition::Inside), r - size, true, |p| 1.0 - p[0]);
        assert!(inner <= own, "a {size} px inside stroke's inner edge is {inner} off round, the dot's own edge {own}");
    }
}

mod corners {
    use super::super::Map;
    use super::super::distance::{Metric, stroke_dist_outside, stroke_inside_distance};

    const N: usize = 200;

    /// Coverage of an axis-aligned rectangle `[x0, x1) × [y0, y1)` at `alpha`, by area.
    fn rect(x0: f32, y0: f32, x1: f32, y1: f32, alpha: f32) -> Vec<f32> {
        let overlap = |lo: f32, hi: f32, p: usize| (hi.min(p as f32 + 1.0) - lo.max(p as f32)).clamp(0.0, 1.0);
        (0..N * N).map(|i| alpha * overlap(x0, x1, i % N) * overlap(y0, y1, i / N)).collect()
    }

    /// The largest error of `field` against the true distance to the edge `y = 60.x` of a rectangle,
    /// along the straight stretch of that edge.
    fn worst_above(field: &[f32], edge: f32, x0: usize, x1: usize, from: usize) -> f32 {
        let mut worst = 0.0f32;
        for y in from..edge as usize {
            for x in x0..x1 {
                worst = worst.max((field[y * N + x] - (edge - (y as f32 + 0.5))).abs());
            }
        }
        worst
    }

    #[test]
    fn an_anti_aliased_rectangle_has_no_bulge_beside_its_corners() {
        for edge in [60.5f32, 60.75, 60.9] {
            let map = Map { w: N, h: N, v: rect(edge, edge, edge + 80.0, edge + 80.0, 1.0) };
            for m in [Metric::Chamfer, Metric::Euclidean] {
                let field = stroke_dist_outside(&map, m);
                let worst = worst_above(&field, edge, edge as usize + 1, edge as usize + 79, 35);
                assert!(worst < 0.3, "rectangle at {edge}: {worst} off the true distance above its top edge");
            }
        }
    }

    #[test]
    fn an_anti_aliased_hole_has_no_bulge_beside_its_corners() {
        for edge in [60.5f32, 60.9] {
            let mut v: Vec<f32> = vec![1.0; N * N];
            for (a, b) in v.iter_mut().zip(rect(edge, edge, edge + 80.0, edge + 80.0, 1.0)) {
                *a -= b;
            }
            let map = Map { w: N, h: N, v };
            let field = stroke_inside_distance(&map, false);
            // Above the hole's top edge, inside the shape: the distance to the hole's edge.
            let worst = worst_above(&field, edge, edge as usize + 1, edge as usize + 79, 35);
            assert!(worst < 0.3, "hole at {edge}: {worst} off the true distance above its top edge");
        }
    }

    #[test]
    fn translucent_hard_edged_shapes_measure_as_before() {
        for alpha in [1.0, 0.5, 0.25] {
            let map = Map { w: N, h: N, v: rect(60.0, 60.0, 100.0, 100.0, alpha) };
            let field = stroke_dist_outside(&map, Metric::Chamfer);
            let plain = super::super::distance::dist_outside_by(&map, Metric::Chamfer);
            for (i, (a, b)) in field.iter().zip(&plain).enumerate() {
                if *b < 19.0 {
                    assert!((a - b).abs() < 1e-4, "alpha {alpha} at ({}, {}): {a} against {b}", i % N, i / N);
                }
            }
        }
    }

    /// The straight top side of a translucent rectangle measures the same all along, up to its
    /// anti-aliased left and right sides: fully and partly covered seeds take the same alpha
    /// correction.
    #[test]
    fn a_translucent_rectangle_has_no_step_beside_its_anti_aliased_sides() {
        for alpha in [0.5, 0.25] {
            let map = Map { w: N, h: N, v: rect(60.1, 60.0, 140.5, 140.0, alpha) };
            for (m, name) in [(Metric::Chamfer, "chamfer"), (Metric::Euclidean, "exact")] {
                let field = stroke_dist_outside(&map, m);
                for y in 35..60 {
                    let middle = field[y * N + 100];
                    for x in 61..140 {
                        let d = field[y * N + x];
                        assert!((d - middle).abs() < 0.05, "{name}, alpha {alpha} at ({x}, {y}): {d}, {middle} in the middle of the side");
                    }
                }
            }
        }
    }

    /// A soft-edged shape (a soft brush, a feathered mask) has no sharp edge pixel: its faint
    /// outer ramp is not opacity, so the stroke measures as `dist_outside_by` does and keeps its
    /// width.
    #[test]
    fn a_soft_edged_shape_keeps_its_stroke_width() {
        for ramp in [4.0f32, 8.0] {
            // A linear ramp up the top side, over `ramp` px ending at y = 60 + ramp.
            let v: Vec<f32> = (0..N * N)
                .map(|i| {
                    let (x, y) = ((i % N) as f32, (i / N) as f32);
                    let across = |lo: f32, hi: f32, p: f32| ((p + 0.5 - lo) / ramp).min((hi - p - 0.5) / ramp).clamp(0.0, 1.0);
                    across(60.0, 140.0, x) * across(60.0, 140.0, y)
                })
                .collect();
            let map = Map { w: N, h: N, v };
            for (m, name) in [(Metric::Chamfer, "chamfer"), (Metric::Euclidean, "exact")] {
                let field = stroke_dist_outside(&map, m);
                let plain = super::super::distance::dist_outside_by(&map, m);
                for (i, (a, b)) in field.iter().zip(&plain).enumerate() {
                    if *b < 19.0 {
                        assert!((a - b).abs() < 0.1, "ramp {ramp}, {name} at ({}, {}): {a} against {b}", i % N, i / N);
                    }
                }
            }
        }
    }

    /// A full seed of a translucent hard-edged shape keeps its alpha correction when a partly
    /// covered pixel is near: a quarter-alpha square with two faint pixels two rows above it.
    #[test]
    fn a_partly_covered_pixel_nearby_keeps_a_translucent_seeds_alpha() {
        let alone = Map { w: N, h: N, v: rect(10.0, 10.0, 30.0, 30.0, 0.25) };
        let mut v = alone.v.clone();
        v[8 * N + 10] = 0.125;
        v[8 * N + 11] = 0.25;
        let near = Map { w: N, h: N, v };
        for (m, name) in [(Metric::Chamfer, "chamfer"), (Metric::Euclidean, "exact")] {
            let (alone, near) = (stroke_dist_outside(&alone, m), stroke_dist_outside(&near, m));
            for (x, y) in [(9usize, 10usize), (9, 11), (8, 12)] {
                let (a, b) = (alone[y * N + x], near[y * N + x]);
                assert!((a - b).abs() < 1e-4, "{name} at ({x}, {y}): {b} with the faint pixels, {a} without");
            }
            // A 1 px outside stroke covers the pixel beside the square as much as without them.
            let coverage = |d: f32| (1.0 - d + 0.5).clamp(0.0, 1.0);
            let (a, b) = (coverage(alone[10 * N + 9]), coverage(near[10 * N + 9]));
            assert!(a < 0.5 && (a - b).abs() < 1e-4, "{name}: a 1 px stroke covers (9, 10) {b} with the faint pixels, {a} without");
        }
    }
}

/// A stroke's maps depend on the shape's alpha no further than `effects::margin`, which damage
/// repaints use as the limit: raising one edge pixel of an anti-aliased rotated rectangle changes
/// no pixel of the outside stroke's coverage further from it.
#[test]
fn an_edge_pixel_changes_the_stroke_no_further_than_the_margin() {
    use super::Map;
    use super::distance::{Metric, stroke_dist_outside};
    const N: usize = 120;
    let rotated = |angle: f32| -> Vec<f32> {
        let (sin, cos) = angle.to_radians().sin_cos();
        (0..N * N)
            .map(|i| {
                let (px, py) = ((i % N) as f32, (i / N) as f32);
                let hits = (0..64)
                    .filter(|k| {
                        let (x, y) = (px + ((k % 8) as f32 + 0.5) / 8.0 - 60.0, py + ((k / 8) as f32 + 0.5) / 8.0 - 60.0);
                        let (u, v) = (x * cos + y * sin, -x * sin + y * cos);
                        u.abs() <= 30.3 && v.abs() <= 22.4
                    })
                    .count();
                hits as f32 / 64.0
            })
            .collect()
    };
    let margin_of = |size: f32| {
        let mut layer = Layer::raster("Rect", photocraft_doc::PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
        layer.effects.items.push(Effect::Stroke(StrokeFx {
            common: FxCommon::new(BlendMode::Normal, 1.0),
            size,
            position: StrokePosition::Outside,
            paint: FxPaint::Color(Color::BLACK),
            overprint: false,
            fill: Default::default(),
        }));
        crate::effects::margin(&layer) as f32
    };
    let field = |v: Vec<f32>| stroke_dist_outside(&Map { w: N, h: N, v }, Metric::Chamfer);
    for angle in [8.0f32, 17.0, 31.0] {
        let base = rotated(angle);
        let before = field(base.clone());
        // Raise every few partly covered pixels in turn.
        for at in (0..N * N).filter(|&i| base[i] > 0.1 && base[i] < 0.9).step_by(5) {
            let mut raised = base.clone();
            raised[at] = (raised[at] + 0.4).min(1.0);
            let after = field(raised);
            for size in [1.0f32, 3.0] {
                let coverage = |d: f32| (size - d + 0.5).clamp(0.0, 1.0);
                let farthest = (0..N * N)
                    .filter(|&i| (coverage(before[i]) - coverage(after[i])).abs() > 1.0 / 255.0)
                    .map(|i| ((i % N) as f32 - (at % N) as f32).hypot((i / N) as f32 - (at / N) as f32))
                    .fold(0.0f32, f32::max);
                let margin = margin_of(size);
                assert!(farthest <= margin, "{angle}°, {size} px stroke, pixel {at}: changes {farthest} px from the edge pixel, margin {margin}");
            }
        }
    }
}
