//! #23394: a layer in one of the special eight blend modes at Fill below 100 % keeps the same
//! interior colour when it gains a layer effect that does not touch its interior. Its Fill stays
//! inside the blend (`psblend::composite_fill`) through the effects premerge, and a stroked
//! shape's vector stroke follows its body.

use photocraft_color::{BlendMode, Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::vector::{Path, ShapeLayer, ShapeStroke, StrokeAlign, Subpath};
use photocraft_doc::{Contour, Document, Effect, Fill, FxCommon, Layer, LayerContent, Shadow};
use photocraft_geom::{Rect, Size};

const SPECIAL_EIGHT: [BlendMode; 8] = [
    BlendMode::ColorBurn,
    BlendMode::LinearBurn,
    BlendMode::ColorDodge,
    BlendMode::LinearDodge,
    BlendMode::VividLight,
    BlendMode::LinearLight,
    BlendMode::HardMix,
    BlendMode::Difference,
];

/// A drop shadow cast well away from the layer: it never reaches the interior.
fn far_shadow() -> Effect {
    Effect::DropShadow(Shadow {
        common: FxCommon::new(BlendMode::Multiply, 0.75),
        color: Color::BLACK,
        angle: 90.0,
        distance: 30.0,
        size: 0.0,
        use_global_light: false,
        spread: 0.0,
        contour: Contour::Linear,
        anti_alias: false,
        noise: 0.0,
        knocks_out: true,
    })
}

fn grey_document() -> Document {
    Document::with_background("t", Size::new(80, 80), ColorMode::Rgb, SampleType::U8, Color::rgb(0.5, 0.5, 0.5))
}

fn px(doc: &Document, x: i32, y: i32) -> [f32; 4] {
    crate::render(doc, Rect::from_xywh(x, y, 1, 1)).px[0]
}

/// The pixel at (`x`, `y`) of `doc`'s top layer in `mode` at Fill 50 %, without and with the far
/// drop shadow.
fn without_and_with_effect(mut doc: Document, mode: BlendMode, x: i32, y: i32) -> ([f32; 4], [f32; 4]) {
    let top = doc.layers.len() - 1;
    doc.layers[top].blend = mode;
    doc.layers[top].fill_opacity = 0.5;
    let plain = px(&doc, x, y);
    doc.layers[top].effects.items = vec![far_shadow()];
    (plain, px(&doc, x, y))
}

fn assert_within_a_level(plain: [f32; 4], with_effect: [f32; 4], what: &str) {
    assert!(
        plain.iter().zip(with_effect).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0 + 1e-4),
        "{what}: {plain:?} without effects, {with_effect:?} with a drop shadow"
    );
}

#[test]
fn an_effect_leaves_the_interior_of_a_special_eight_layer_at_partial_fill_unchanged() {
    for mode in SPECIAL_EIGHT {
        let mut doc = grey_document();
        let mut layer = Layer::raster("square", doc.pixel_format());
        layer.surface_mut().unwrap().fill_rect(Rect::from_xywh(10, 10, 20, 20), &[0.3, 0.6, 0.8, 1.0]);
        doc.layers.push(layer);
        let (plain, with_effect) = without_and_with_effect(doc, mode, 20, 20);
        assert_within_a_level(plain, with_effect, &format!("{mode:?}"));
    }
}

#[test]
fn an_effect_leaves_the_vector_stroke_of_a_special_eight_shape_at_partial_fill_unchanged() {
    for mode in SPECIAL_EIGHT {
        let mut doc = grey_document();
        let path = Path::new(vec![Subpath::polygon(&[(10.0, 10.0), (30.0, 10.0), (30.0, 30.0), (10.0, 30.0)])]);
        let stroke = ShapeStroke { width: 4.0, align: StrokeAlign::Inside, paint: Fill::Solid(Color::rgb(0.2, 0.7, 0.4)), ..ShapeStroke::default() };
        let mut shape = ShapeLayer { path, fill: Some(Fill::Solid(Color::rgb(0.3, 0.6, 0.8))), stroke: Some(stroke), ..ShapeLayer::default() };
        shape.cache = Some(photocraft_vector::render_shape(&shape, PixelFormat::RGBA8, doc.bounds()));
        doc.layers.push(Layer::new("shape", LayerContent::Shape(shape)));
        // (12, 20) is on the inside stroke, (20, 20) on the fill.
        let (plain, with_effect) = without_and_with_effect(doc.clone(), mode, 12, 20);
        assert_within_a_level(plain, with_effect, &format!("{mode:?} vector stroke"));
        let (plain, with_effect) = without_and_with_effect(doc, mode, 20, 20);
        assert_within_a_level(plain, with_effect, &format!("{mode:?} shape fill"));
    }
}
