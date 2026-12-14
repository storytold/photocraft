use photocraft_color::{BlendMode, Color, ColorMode, SampleType};
use photocraft_doc::vector::StrokeAlign;
use photocraft_doc::{Document, Effect, Fill, FxCommon, FxPaint, Layer, LayerContent, ShapeLayer, ShapeStroke, StrokeFx, StrokePosition};
use photocraft_geom::Size;

/// A transparent document with an unfilled ellipse whose own 2 px stroke is orange, with an outside Stroke effect
/// `fx` px wide in blue (none at 0).
fn ring(fx: f32) -> Document {
    let mut doc = Document::new("Unfilled shape stroke", Size::new(120, 120), ColorMode::Rgb, SampleType::U8);
    let mut shape = ShapeLayer {
        path: photocraft_vector::shapes::ellipse(20.0, 20.0, 80.0, 80.0),
        fill: None,
        stroke: Some(ShapeStroke { width: 2.0, paint: Fill::Solid(Color::rgb(1.0, 0.5, 0.0)), align: StrokeAlign::Center, ..Default::default() }),
        ..Default::default()
    };
    shape.cache = Some(photocraft_vector::render_shape(&shape, doc.pixel_format(), doc.bounds()));
    let mut layer = Layer::new("Ellipse", LayerContent::Shape(shape));
    if fx > 0.0 {
        layer.effects.items.push(Effect::Stroke(StrokeFx {
            common: FxCommon::new(BlendMode::Normal, 1.0),
            size: fx,
            position: StrokePosition::Outside,
            paint: FxPaint::Color(Color::rgb(0.0, 0.0, 1.0)),
            overprint: false,
        }));
    }
    doc.layers.push(layer);
    doc
}

/// An outside Stroke effect on a shape with no fill runs under the antialiased fringe of the shape's own stroke: an edge
/// pixel the ring covers only in part ends opaque, as it does beside a filled shape, instead of letting the backdrop
/// show through between the ring and the stroke effect.
#[test]
fn an_outside_stroke_leaves_no_gap_under_an_unfilled_shapes_edge_pixels() {
    let (bare, stroked) = (ring(0.0), ring(1.0));
    let (bare, stroked) = (crate::render(&bare, bare.bounds()), crate::render(&stroked, stroked.bounds()));
    let mut edges = 0;
    for y in 0..120 {
        for x in 0..120 {
            let a = bare.get(x, y)[3];
            if a > 0.05 && a < 0.95 {
                edges += 1;
                let out = stroked.get(x, y)[3];
                assert!(out > 0.95, "edge pixel ({x}, {y}) of coverage {a} ends at alpha {out}: the backdrop shows through");
            }
        }
    }
    assert!(edges > 100, "the ring has an antialiased fringe ({edges} pixels)");
}

/// A document with a rectangle filled half-transparent red and edged by an opaque centred 2 px stroke of its own, with a
/// blue outside Stroke effect `fx` px wide (none at 0).
fn see_through_box(fx: f32) -> Document {
    let mut doc = Document::new("See-through shape stroke", Size::new(80, 80), ColorMode::Rgb, SampleType::U8);
    let mut shape = ShapeLayer {
        path: photocraft_vector::shapes::rect(20.0, 20.0, 40.0, 40.0),
        fill: Some(Fill::Solid(Color::rgba(1.0, 0.0, 0.0, 0.5))),
        stroke: Some(ShapeStroke { width: 2.0, paint: Fill::Solid(Color::rgb(0.0, 0.0, 0.0)), align: StrokeAlign::Center, ..Default::default() }),
        ..Default::default()
    };
    shape.cache = Some(photocraft_vector::render_shape(&shape, doc.pixel_format(), doc.bounds()));
    let mut layer = Layer::new("Box", LayerContent::Shape(shape));
    if fx > 0.0 {
        layer.effects.items.push(Effect::Stroke(StrokeFx {
            common: FxCommon::new(BlendMode::Normal, 1.0),
            size: fx,
            position: StrokePosition::Outside,
            paint: FxPaint::Color(Color::rgb(0.0, 0.0, 1.0)),
            overprint: false,
        }));
    }
    doc.layers.push(layer);
    doc
}

/// The outside stroke fills only the part of an edge pixel the outline leaves: a see-through fill's own transparency is
/// not an edge, so the stroke does not show through the shape's interior.
#[test]
fn an_outside_stroke_stays_out_of_a_see_through_shapes_interior() {
    let (bare, stroked) = (see_through_box(0.0), see_through_box(1.0));
    let (bare, stroked) = (crate::render(&bare, bare.bounds()), crate::render(&stroked, stroked.bounds()));
    for (x, y) in [(40, 40), (25, 30), (54, 50)] {
        let (b, s) = (bare.get(x, y), stroked.get(x, y));
        assert!(b[3] < 0.9, "the interior at ({x}, {y}) is see-through ({b:?})");
        assert!((s[3] - b[3]).abs() < 0.02 && s[2] - b[2] < 0.02, "the interior at ({x}, {y}) changed from {b:?} to {s:?} under the stroke effect");
    }
}
