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
