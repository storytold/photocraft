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
