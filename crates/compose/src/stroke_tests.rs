//! Stroke effects on shape layers: the outline, the vector stroke's place, gradient frames.

use super::*;
use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::vector::{Path, ShapeLayer, ShapeStroke, StrokeAlign, Subpath};
use photocraft_doc::{Contour, Effect, FxCommon, FxPaint, Gradient, GradientStyle, Layer, LayerContent, LayerMask, Shadow, StrokeFx, StrokePosition};
use photocraft_geom::Size;

const E: f32 = 2.0 / 255.0;

fn close4(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= E)
}

fn doc(w: u32, h: u32) -> Document {
    Document::with_background("t", Size::new(w, h), ColorMode::Rgb, SampleType::U8, Color::WHITE)
}

fn px(doc: &Document, x: i32, y: i32) -> [f32; 4] {
    render(doc, Rect::from_xywh(x, y, 1, 1)).px[0]
}

fn stroke(size: f32, position: StrokePosition, paint: FxPaint) -> Effect {
    Effect::Stroke(StrokeFx { common: FxCommon::new(BlendMode::Normal, 1.0), size, position, paint, overprint: false, fill: Default::default() })
}

fn blue() -> FxPaint {
    FxPaint::Color(Color::rgb(0.0, 0.0, 1.0))
}

/// A shape layer over the square `x0..x1` with its Photoshop-style cached pixels.
fn shape(x0: f64, x1: f64, fill: Fill, stroke: Option<ShapeStroke>) -> Layer {
    let path = Path::new(vec![Subpath::polygon(&[(x0, x0), (x1, x0), (x1, x1), (x0, x1)])]);
    let mut sh = ShapeLayer { path, fill: Some(fill), stroke, live: None, cache: None, psd_raw: None, ..ShapeLayer::default() };
    sh.cache = Some(photocraft_vector::render_shape(&sh, PixelFormat::RGBA8, Rect::new(0, 0, 40, 40)));
    Layer::new("shape", LayerContent::Shape(sh))
}

fn gradient_shape(width: u32, height: u32) -> ShapeLayer {
    let (w, h) = (f64::from(width), f64::from(height));
    ShapeLayer {
        path: Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)])]),
        fill: Some(Fill::gradient(vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], 0.0, 1.0, GradientStyle::Linear, false)),
        stroke: Some(ShapeStroke { width: 4.0, ..ShapeStroke::default() }),
        live: None,
        cache: None,
        psd_raw: None,
        ..ShapeLayer::default()
    }
}

#[test]
fn split_stroked_gradient_with_effect_keeps_document_precision() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let mut d = Document::with_background("t", Size::new(4000, 40), ColorMode::Rgb, depth, Color::WHITE);
        let mut sh = gradient_shape(4000, 40);
        sh.cache = Some(photocraft_vector::render_shape(&sh, d.pixel_format(), d.bounds()));
        let mut layer = Layer::new("gradient shape", LayerContent::Shape(sh));
        layer.effects.items = vec![stroke(1.0, StrokePosition::Outside, blue())];
        d.layers.push(layer);
        let row = render(&d, Rect::from_xywh(0, 20, 4000, 1));
        let mut levels: Vec<u32> = row.px.iter().map(|p| (p[0] * 65535.0).round() as u32).collect();
        levels.sort_unstable();
        levels.dedup();
        if depth == SampleType::U8 {
            assert!(levels.len() <= 256, "8-bit control: {} levels", levels.len());
        } else {
            assert!(levels.len() > 3000, "{depth:?}: split gradient has only {} levels", levels.len());
        }
    }
}

#[test]
fn split_cache_keeps_same_shape_separate_at_each_document_depth() {
    let canvas = Rect::new(0, 0, 64, 8);
    let mut sh = gradient_shape(64, 8);
    // Keep the shape and cached tile identities identical while only the document depth changes.
    sh.cache = Some(photocraft_vector::render_shape(&sh, PixelFormat::RGBA32F, canvas));
    let mut layer = Layer::new("same shape", LayerContent::Shape(sh.clone()));
    layer.effects.items = vec![stroke(1.0, StrokePosition::Outside, blue())];
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32, SampleType::U8] {
        let mut d = Document::with_background("t", Size::new(64, 8), ColorMode::Rgb, depth, Color::WHITE);
        d.layers.push(layer.clone());
        let expected = photocraft_vector::render_shape(&sh, PixelFormat::RGBA8.with_sample(depth), canvas).pixel(17, 4)[0];
        let actual = px(&d, 17, 4)[0];
        assert!((actual - expected).abs() < 1e-6, "{depth:?}: got {actual}, expected {expected}; split cache must include document depth");
    }
}

#[test]
fn outline_share_treats_stroke_and_shape_as_disjoint_areas() {
    // Outside the shape the stroke covers the pixel; inside it nothing.
    assert_eq!(effects::outline_share(0.0, 0.0), 1.0);
    assert_eq!(effects::outline_share(1.0, 0.3), 0.0);
    assert_eq!(effects::outline_share(1.0, 1.0), 0.0);
    // Beneath an opaque edge pixel the result ends opaque: share + l (1 - share) = 1 - cov + l.
    let (cov, l) = (0.6, 0.6);
    let s = effects::outline_share(cov, l);
    assert!((s + l * (1.0 - s) - (1.0 - cov + l).min(1.0)).abs() < 1e-6);
    // A faded fill keeps the edge part of the stroke only.
    let s = effects::outline_share(0.6, 0.0);
    assert!((s - 0.4).abs() < 1e-6);
    assert_eq!(effects::outline_share(0.5, 1.0), 1.0);
    assert!(effects::outline_share(f32::NAN, 0.5).is_finite() || effects::outline_share(f32::NAN, 0.5).is_nan());
}

#[test]
fn filled_shape_stroke_follows_the_outline_where_the_fill_fades_out() {
    let mut d = doc(40, 40);
    let mut transparent = Color::rgb(1.0, 0.0, 0.0);
    transparent.alpha = 0.0;
    let fade = Fill::gradient(vec![(0.0, Color::rgb(1.0, 0.0, 0.0)), (1.0, transparent)], 0.0, 1.0, GradientStyle::Linear, false);
    let mut l = shape(10.0, 30.0, fade, None);
    l.effects.items = vec![stroke(3.0, StrokePosition::Outside, blue()), stroke(2.0, StrokePosition::Inside, FxPaint::Color(Color::rgb(0.0, 1.0, 0.0)))];
    d.layers.push(l);
    // The opaque side and the faded side both carry the outside stroke along the path.
    assert!(close4(px(&d, 8, 20), [0.0, 0.0, 1.0, 1.0]), "{:?}", px(&d, 8, 20));
    assert!(close4(px(&d, 31, 20), [0.0, 0.0, 1.0, 1.0]), "{:?}", px(&d, 31, 20));
    // ... and the inside stroke, even where the fill is transparent.
    assert!(close4(px(&d, 28, 20), [0.0, 1.0, 0.0, 1.0]), "{:?}", px(&d, 28, 20));
    // Between them the faded fill shows the background.
    assert!(px(&d, 25, 20)[0] > 0.9 && px(&d, 25, 20)[1] > 0.5, "{:?}", px(&d, 25, 20));
}

#[test]
fn outside_stroke_fills_the_rest_of_a_shapes_edge_pixel() {
    // The right edge at x = 30.5 covers half of column 30: an opaque fill and the stroke beneath
    // it end opaque there (no seam of backdrop between them).
    let mut d = Document::new("t", Size::new(40, 40), ColorMode::Rgb, SampleType::U8);
    let mut l = shape(10.0, 30.5, Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), None);
    l.effects.items = vec![stroke(3.0, StrokePosition::Outside, blue())];
    d.layers.clear();
    d.layers.push(l);
    let p = px(&d, 30, 20);
    assert!((p[3] - 1.0).abs() <= E, "{p:?}");
    assert!((p[0] - 0.5).abs() <= 0.02 && (p[2] - 0.5).abs() <= 0.02, "{p:?}");
}

#[test]
fn zero_layer_fill_leaves_the_shapes_vector_stroke_visible() {
    let mut d = doc(40, 40);
    let stroke = ShapeStroke { width: 4.0, align: StrokeAlign::Inside, paint: Fill::Solid(Color::BLACK), ..ShapeStroke::default() };
    let mut layer = shape(10.0, 30.0, Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), Some(stroke));
    layer.fill_opacity = 0.0;
    d.layers.push(layer);

    assert!(close4(px(&d, 20, 20), [1.0; 4]), "the fill should reveal the white backdrop");
    let edge = px(&d, 12, 20);
    assert!(close4(edge, [0.0, 0.0, 0.0, 1.0]), "the vector stroke should still be black: {edge:?}");
}

#[test]
fn layer_fill_preserves_a_half_pixel_of_aligned_stroke() {
    for (align, edge) in [(StrokeAlign::Inside, [0.0, 0.0, 0.0, 0.5]), (StrokeAlign::Outside, [0.5, 0.0, 0.0, 1.0])] {
        let mut d = doc(40, 40);
        let mut sh = ShapeLayer {
            path: photocraft_vector::shapes::rect(10.5, 10.0, 20.0, 20.0),
            fill: Some(Fill::Solid(Color::rgb(1.0, 0.0, 0.0))),
            stroke: Some(ShapeStroke { width: 2.0, align, ..Default::default() }),
            ..Default::default()
        };
        // A cached half-pixel of black stroke, with red fill on the other half only for Outside.
        let mut cache = photocraft_vector::render_shape(&sh, PixelFormat::RGBA8, d.bounds());
        cache.fill_rect(Rect::new(10, 20, 11, 21), &edge);
        sh.cache = Some(cache);
        let mut layer = Layer::new("shape", LayerContent::Shape(sh));
        layer.fill_opacity = 0.0;
        d.layers.push(layer);
        let stroke = px(&d, 10, 20);
        assert!(close4(stroke, [0.5, 0.5, 0.5, 1.0]), "{align:?} {stroke:?}");
        d.layers[1].fill_opacity = 0.5;
        let partial = px(&d, 10, 20);
        let expected = if align == StrokeAlign::Inside { stroke } else { [0.5, 0.25, 0.25, 1.0] };
        assert!(close4(partial, expected), "{align:?} {partial:?}");
    }
}

#[test]
fn cached_pattern_interior_takes_fill_without_fading_the_vector_stroke() {
    let mut d = doc(40, 40);
    let stroke = ShapeStroke { width: 4.0, opacity: 0.5, align: StrokeAlign::Inside, paint: Fill::Solid(Color::BLACK), ..ShapeStroke::default() };
    // Model the combined fill and stroke pixels stored by a pattern-filled PSD.
    let path = Path::new(vec![Subpath::polygon(&[(10.0, 10.0), (30.0, 10.0), (30.0, 30.0), (10.0, 30.0)])]);
    let mut sh = ShapeLayer { path, fill: Some(Fill::Solid(Color::rgb(1.0, 0.0, 0.0))), stroke: Some(stroke), ..ShapeLayer::default() };
    sh.cache = Some(photocraft_vector::render_shape(&sh, PixelFormat::RGBA8, d.bounds()));
    sh.fill = Some(Fill::Pattern { name: "pattern".into(), id: "pattern".into(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) });
    let mut layer = Layer::new("shape", LayerContent::Shape(sh));
    layer.fill_opacity = 0.0;
    d.layers.push(layer);
    let interior = px(&d, 20, 20);
    let edge = px(&d, 12, 20);
    assert!(close4(interior, [1.0; 4]), "cached pattern leaked through zero Fill: {interior:?}");
    assert!(close4(edge, [0.5, 0.5, 0.5, 1.0]), "only the translucent black stroke should remain: {edge:?}");

    d.layers[1].fill_opacity = 0.5;
    let interior = px(&d, 20, 20);
    let edge = px(&d, 12, 20);
    assert!(close4(interior, [1.0, 0.5, 0.5, 1.0]), "partial Fill should show the cached pattern: {interior:?}");
    assert!(close4(edge, [0.5, 0.25, 0.25, 1.0]), "the pattern should show behind the stroke: {edge:?}");
}

#[test]
fn layer_fill_scales_the_interior_while_opacity_and_mask_scale_the_vector_stroke() {
    let mut d = doc(40, 40);
    let stroke = ShapeStroke { width: 4.0, align: StrokeAlign::Inside, paint: Fill::Solid(Color::BLACK), ..ShapeStroke::default() };
    let mut layer = shape(10.0, 30.0, Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), Some(stroke));
    layer.fill_opacity = 0.5;
    layer.opacity = 0.5;
    let mut mask = LayerMask::reveal_all();
    mask.surface = photocraft_raster::Surface::with_default(PixelFormat::GRAY8, &[0.5]);
    layer.mask = Some(mask);
    d.layers.push(layer);

    assert!(close4(px(&d, 20, 20), [1.0, 0.875, 0.875, 1.0]));
    let edge = px(&d, 12, 20);
    assert!(close4(edge, [0.75, 0.75, 0.75, 1.0]), "the stroke should take the mask and layer opacity once: {edge:?}");
}

#[test]
fn zero_layer_fill_preserves_the_vector_stroke_on_a_clipped_shape() {
    let mut d = doc(40, 40);
    let base = Color::rgb(0.2, 0.5, 0.8);
    d.layers.push(shape(0.0, 24.0, Fill::Solid(base), None));
    let stroke = ShapeStroke { width: 4.0, align: StrokeAlign::Inside, paint: Fill::Solid(Color::BLACK), ..ShapeStroke::default() };
    let mut layer = shape(10.0, 30.0, Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), Some(stroke));
    layer.fill_opacity = 0.0;
    layer.clipped = true;
    d.layers.push(layer);

    assert!(close4(px(&d, 20, 20), [0.2, 0.5, 0.8, 1.0]), "the cleared interior should reveal the colored clipping base");
    assert!(close4(px(&d, 28, 20), [1.0; 4]), "the stroke should stay inside the clipping base");
    let edge = px(&d, 12, 20);
    assert!(close4(edge, [0.0, 0.0, 0.0, 1.0]), "the clipped stroke should still be black: {edge:?}");
}

#[test]
fn zero_layer_fill_keeps_the_vector_stroke_with_drop_shadow() {
    let mut d = doc(40, 40);
    let stroke = ShapeStroke { width: 4.0, align: StrokeAlign::Inside, paint: Fill::Solid(Color::BLACK), ..ShapeStroke::default() };
    let mut layer = shape(10.0, 30.0, Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), Some(stroke));
    layer.fill_opacity = 0.0;
    layer.effects.items.push(Effect::DropShadow(Shadow {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        color: Color::rgb(0.0, 0.0, 1.0),
        angle: 180.0,
        distance: 6.0,
        size: 0.0,
        use_global_light: false,
        spread: 0.0,
        contour: Contour::Linear,
        anti_alias: false,
        noise: 0.0,
        knocks_out: true,
    }));
    d.layers.push(layer);

    assert!(close4(px(&d, 12, 20), [0.0, 0.0, 0.0, 1.0]), "drop shadow should leave the vector stroke in front");
    let outside = px(&d, 33, 20);
    assert!(close4(outside, [0.0, 0.0, 1.0, 1.0]), "the shadow should still paint beyond the shape: {outside:?}");
}

#[test]
fn zero_fill_special_blends_keep_the_stroke_with_transparency_shapes_on_or_off() {
    let bg = Color::rgb(0.4, 0.5, 0.6);
    let ink = Color::rgb(0.8, 0.7, 0.3);
    for mode in [BlendMode::Difference, BlendMode::ColorDodge] {
        let mut d = Document::with_background("t", Size::new(40, 40), ColorMode::Rgb, SampleType::U8, bg);
        let stroke = ShapeStroke { width: 4.0, opacity: 0.5, align: StrokeAlign::Inside, paint: Fill::Solid(ink), ..ShapeStroke::default() };
        let mut layer = shape(10.0, 30.0, Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), Some(stroke));
        layer.blend = mode;
        d.layers.push(layer);
        let backdrop = px(&d, 1, 1);
        d.layers[1].fill_opacity = 0.0;
        let shaped_edge = px(&d, 12, 20);
        for transparency_shapes in [true, false] {
            d.layers[1].advanced.transparency_shapes = transparency_shapes;
            d.layers[1].fill_opacity = 0.0;
            assert!(close4(px(&d, 20, 20), backdrop), "{mode:?}: the zero-Fill interior should be clear");
            let edge = px(&d, 12, 20);
            assert!(
                if mode == BlendMode::Difference { edge[1] < backdrop[1] - E } else { edge[0] > backdrop[0] + E },
                "{mode:?}: the zero-Fill stroke should still use the layer's blend mode"
            );
            assert!(close4(edge, shaped_edge), "{mode:?}: the remaining stroke keeps its own coverage with Transparency Shapes Layer off");
            // Do not require today's stroke colour at positive Fill. The special blend equations
            // still handle those settings, and their shape stroke behaviour needs a reference.
            d.layers[1].fill_opacity = 0.5;
            assert!(!close4(px(&d, 20, 20), backdrop), "{mode:?}: nonzero Fill should affect the interior");
        }
    }
}

#[test]
fn zero_layer_fill_keeps_the_vector_stroke_above_an_interior_effect() {
    let mut d = doc(40, 40);
    let stroke = ShapeStroke { width: 4.0, align: StrokeAlign::Inside, paint: Fill::Solid(Color::BLACK), ..ShapeStroke::default() };
    let mut layer = shape(10.0, 30.0, Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), Some(stroke));
    layer.fill_opacity = 0.0;
    layer.effects.items = vec![Effect::ColorOverlay { common: FxCommon::new(BlendMode::Normal, 1.0), color: Color::rgb(0.0, 0.0, 1.0) }];
    d.layers.push(layer);

    assert!(close4(px(&d, 20, 20), [0.0, 0.0, 1.0, 1.0]), "the overlay should remain visible");
    let edge = px(&d, 12, 20);
    assert!(close4(edge, [0.0, 0.0, 0.0, 1.0]), "the stroke should stay above the overlay: {edge:?}");
}

#[test]
fn vector_stroke_stays_above_interior_effects_and_below_the_stroke_effect() {
    let mut d = doc(40, 40);
    let vs = ShapeStroke { width: 4.0, align: StrokeAlign::Inside, paint: Fill::Solid(Color::rgb(0.0, 1.0, 0.0)), ..ShapeStroke::default() };
    let mut l = shape(10.0, 30.0, Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), Some(vs));
    l.effects.items = vec![
        Effect::ColorOverlay { common: FxCommon::new(BlendMode::Normal, 1.0), color: Color::rgb(0.0, 0.0, 1.0) },
        stroke(1.0, StrokePosition::Inside, FxPaint::Color(Color::rgb(1.0, 1.0, 0.0))),
    ];
    d.layers.push(l);
    assert!(close4(px(&d, 10, 20), [1.0, 1.0, 0.0, 1.0]), "stroke effect on top: {:?}", px(&d, 10, 20));
    assert!(close4(px(&d, 12, 20), [0.0, 1.0, 0.0, 1.0]), "vector stroke over the overlay: {:?}", px(&d, 12, 20));
    assert!(close4(px(&d, 20, 20), [0.0, 0.0, 1.0, 1.0]), "overlay on the fill: {:?}", px(&d, 20, 20));
}

/// A Multiply shape layer with a drop shadow merges into the backdrop before its interior
/// effects. Its vector stroke is still the layer's own pixels, so it multiplies too: a white
/// stroke leaves a mid-grey backdrop grey, at full and reduced Fill (#21901).
#[test]
fn a_premerged_layers_vector_stroke_takes_the_layer_blend_mode() {
    let grey = [0.5, 0.5, 0.5, 1.0];
    let mut d = Document::with_background("t", Size::new(40, 40), ColorMode::Rgb, SampleType::U8, Color::rgb(0.5, 0.5, 0.5));
    let vs = ShapeStroke { width: 4.0, align: StrokeAlign::Inside, paint: Fill::Solid(Color::WHITE), ..ShapeStroke::default() };
    let mut l = shape(10.0, 30.0, Fill::Solid(Color::WHITE), Some(vs));
    l.blend = BlendMode::Multiply;
    l.effects.items = vec![Effect::DropShadow(Shadow {
        common: FxCommon::new(BlendMode::Multiply, 0.75),
        color: Color::BLACK,
        angle: 90.0,
        distance: 3.0,
        size: 0.0,
        use_global_light: false,
        spread: 0.0,
        contour: Contour::Linear,
        anti_alias: false,
        noise: 0.0,
        knocks_out: true,
    })];
    d.layers.push(l);
    assert!(effects::premerges_layer(&d.layers[1]));
    for fill in [1.0, 0.5] {
        d.layers[1].fill_opacity = fill;
        assert!(close4(px(&d, 20, 20), grey), "Fill {fill}: white fill multiplies to the backdrop: {:?}", px(&d, 20, 20));
        assert!(close4(px(&d, 12, 20), grey), "Fill {fill}: white stroke multiplies to the backdrop: {:?}", px(&d, 12, 20));
    }
}

/// In the special eight blend modes Fill below 100 % is part of the blend. A layer effect that does not touch the
/// interior (a drop shadow beside the shape) leaves the layer's own colour as it is without effects, in its fill and
/// its vector stroke (#23394).
#[test]
fn a_special_eight_layers_fill_stays_in_its_blend_with_layer_effects() {
    let modes = [
        BlendMode::ColorBurn,
        BlendMode::LinearBurn,
        BlendMode::ColorDodge,
        BlendMode::LinearDodge,
        BlendMode::VividLight,
        BlendMode::LinearLight,
        BlendMode::HardMix,
        BlendMode::Difference,
    ];
    for mode in modes {
        assert!(psblend::fill_is_special(mode), "{mode:?} is one of the special eight");
        let mut d = Document::with_background("t", Size::new(40, 40), ColorMode::Rgb, SampleType::U8, Color::rgb(0.5, 0.5, 0.5));
        let vs = ShapeStroke { width: 4.0, align: StrokeAlign::Inside, paint: Fill::Solid(Color::rgb(0.8, 0.3, 0.6)), ..ShapeStroke::default() };
        let mut l = shape(10.0, 30.0, Fill::Solid(Color::rgb(0.3, 0.6, 0.8)), Some(vs));
        l.blend = mode;
        l.fill_opacity = 0.5;
        d.layers.push(l);
        let plain = (px(&d, 20, 20), px(&d, 12, 20));
        d.layers[1].effects.items = vec![Effect::DropShadow(Shadow {
            common: FxCommon::new(BlendMode::Normal, 1.0),
            color: Color::BLACK,
            angle: 180.0,
            distance: 6.0,
            size: 0.0,
            use_global_light: false,
            spread: 0.0,
            contour: Contour::Linear,
            anti_alias: false,
            noise: 0.0,
            knocks_out: true,
        })];
        assert!(effects::premerges_layer(&d.layers[1]));
        let fx = (px(&d, 20, 20), px(&d, 12, 20));
        assert!(within_a_level(fx.0, plain.0), "{mode:?}: the fill with an effect {:?} matches it without {:?}", fx.0, plain.0);
        assert!(within_a_level(fx.1, plain.1), "{mode:?}: the vector stroke with an effect {:?} matches it without {:?}", fx.1, plain.1);
    }
}

/// The issue's ±1 level (#23394).
fn within_a_level(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1.0 / 255.0 + 1e-4)
}

/// The edges of the special-eight Fill rule with an effect that premerges the layer: a stroked shape at Fill 50 % over
/// transparency keeps its partial cover, unfilled or over its own fill (the stroke replaces the premerged pixel, whose
/// backdrop its blend already holds), and at Fill 0 the stroke keeps its whole blend, each as without the effect
/// (#23394).
#[test]
fn a_special_eight_stroke_keeps_its_cover_over_transparency_and_at_fill_zero() {
    let shadow = Effect::DropShadow(Shadow {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        color: Color::BLACK,
        angle: 180.0,
        distance: 6.0,
        size: 0.0,
        use_global_light: false,
        spread: 0.0,
        contour: Contour::Linear,
        anti_alias: false,
        noise: 0.0,
        knocks_out: true,
    });
    let vs = ShapeStroke { width: 4.0, align: StrokeAlign::Inside, paint: Fill::Solid(Color::rgb(0.8, 0.3, 0.6)), ..ShapeStroke::default() };
    // (over transparency, unfilled, Fill)
    for (transparent, unfilled, fill) in [(true, true, 0.5), (true, false, 0.5), (false, false, 0.0), (false, true, 0.0)] {
        let mut d = if transparent {
            Document::new("t", Size::new(40, 40), ColorMode::Rgb, SampleType::U8)
        } else {
            Document::with_background("t", Size::new(40, 40), ColorMode::Rgb, SampleType::U8, Color::rgb(0.5, 0.5, 0.5))
        };
        let mut l = shape(10.0, 30.0, Fill::Solid(Color::rgb(0.3, 0.6, 0.8)), Some(vs.clone()));
        if unfilled && let LayerContent::Shape(sh) = &mut l.content {
            sh.fill = None;
            sh.cache = Some(photocraft_vector::render_shape(sh, PixelFormat::RGBA8, Rect::new(0, 0, 40, 40)));
        }
        l.blend = BlendMode::Difference;
        l.fill_opacity = fill;
        d.layers.push(l);
        let top = d.layers.len() - 1;
        let plain = px(&d, 12, 20);
        d.layers[top].effects.items = vec![shadow.clone()];
        assert!(effects::premerges_layer(&d.layers[top]));
        let fx = px(&d, 12, 20);
        let case = format!("transparent {transparent}, unfilled {unfilled}, Fill {fill}");
        assert!(plain[3] > 0.0, "{case}: the stroke shows without the effect: {plain:?}");
        assert!(within_a_level(fx, plain), "{case}: the stroke with an effect {fx:?} matches it without {plain:?}");
    }
}

/// The premerged layer's vector stroke covers an opaque colour overlay (it sits above the
/// interior effects) and blends against the backdrop, not the overlay; the Stroke effect stays
/// on top, and the layer Opacity and mask apply once (#21901).
#[test]
fn a_premerged_layers_vector_stroke_covers_interior_effects_in_the_layer_mode() {
    let mut d = Document::with_background("t", Size::new(40, 40), ColorMode::Rgb, SampleType::U8, Color::rgb(0.5, 0.5, 0.5));
    let vs = ShapeStroke { width: 4.0, align: StrokeAlign::Inside, paint: Fill::Solid(Color::rgb(0.5, 1.0, 1.0)), ..ShapeStroke::default() };
    let mut l = shape(10.0, 30.0, Fill::Solid(Color::WHITE), Some(vs));
    l.blend = BlendMode::Multiply;
    l.effects.items = vec![
        Effect::ColorOverlay { common: FxCommon::new(BlendMode::Normal, 1.0), color: Color::rgb(0.0, 0.0, 1.0) },
        stroke(1.0, StrokePosition::Inside, FxPaint::Color(Color::rgb(1.0, 1.0, 0.0))),
    ];
    d.layers.push(l);
    assert!(close4(px(&d, 10, 20), [1.0, 1.0, 0.0, 1.0]), "stroke effect on top: {:?}", px(&d, 10, 20));
    assert!(close4(px(&d, 20, 20), [0.0, 0.0, 1.0, 1.0]), "overlay on the fill: {:?}", px(&d, 20, 20));
    // (0.5, 1, 1) multiplied onto grey: (0.25, 0.5, 0.5), with no trace of the blue overlay.
    assert!(close4(px(&d, 12, 20), [0.25, 0.5, 0.5, 1.0]), "vector stroke multiplied onto the backdrop: {:?}", px(&d, 12, 20));

    // Opacity 50 % and a 50 % mask: a quarter of the way from the backdrop to the stroke.
    d.layers[1].opacity = 0.5;
    let mut m = LayerMask::reveal_all();
    m.surface = photocraft_raster::Surface::with_default(PixelFormat::GRAY8, &[0.5]);
    d.layers[1].mask = Some(m);
    let p = px(&d, 12, 20);
    assert!(close4(p, [0.4375, 0.5, 0.5, 1.0]), "mask and opacity once: {p:?}");
}

#[test]
fn interior_effects_cover_the_stroke_of_a_shape_without_a_fill() {
    // #16271: a stroke-only ring with a Gradient Overlay shows the gradient, not the stroke colour.
    let mut d = doc(40, 40);
    let vs = ShapeStroke { width: 6.0, align: StrokeAlign::Inside, paint: Fill::Solid(Color::rgb(0.0, 1.0, 0.0)), ..ShapeStroke::default() };
    let mut l = shape(10.0, 30.0, Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), Some(vs));
    if let LayerContent::Shape(sh) = &mut l.content {
        sh.fill = None;
        sh.cache = Some(photocraft_vector::render_shape(sh, PixelFormat::RGBA8, Rect::new(0, 0, 40, 40)));
    }
    let gradient = Gradient { stops: vec![(0.0, Color::rgb(0.0, 0.0, 1.0)), (1.0, Color::rgb(1.0, 0.0, 1.0))], ..Gradient::default() };
    l.effects.items = vec![Effect::GradientOverlay { common: FxCommon::new(BlendMode::Normal, 1.0), gradient, dither: false, interpolation: None }];
    d.layers.push(l);
    let (top, bottom) = (px(&d, 20, 12), px(&d, 20, 27));
    assert!(top[1] < E && bottom[1] < E, "the overlay hides the green stroke: {top:?} {bottom:?}");
    assert!((top[0] - bottom[0]).abs() > 0.5, "the ring carries the gradient: {top:?} {bottom:?}");
    assert!(close4(px(&d, 20, 20), [1.0, 1.0, 1.0, 1.0]), "the hollow middle shows the background: {:?}", px(&d, 20, 20));
}

#[test]
fn grouped_interior_fill_keeps_the_stroke_of_a_shape_without_a_fill() {
    // Blend Interior Effects as Group at Fill 0 scales the interior group away, not the vector stroke.
    let mut d = doc(40, 40);
    let vs = ShapeStroke { width: 6.0, align: StrokeAlign::Inside, paint: Fill::Solid(Color::rgb(0.0, 1.0, 0.0)), ..ShapeStroke::default() };
    let mut l = shape(10.0, 30.0, Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), Some(vs));
    if let LayerContent::Shape(sh) = &mut l.content {
        sh.fill = None;
        sh.cache = Some(photocraft_vector::render_shape(sh, PixelFormat::RGBA8, Rect::new(0, 0, 40, 40)));
    }
    l.fill_opacity = 0.0;
    l.advanced.blend_interior = true;
    l.effects.items = vec![Effect::DropShadow(Shadow {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        color: Color::rgb(0.0, 0.0, 1.0),
        angle: 180.0,
        distance: 6.0,
        size: 0.0,
        use_global_light: false,
        spread: 0.0,
        contour: Contour::Linear,
        anti_alias: false,
        noise: 0.0,
        knocks_out: true,
    })];
    d.layers.push(l);
    let ring = px(&d, 20, 12);
    assert!(close4(ring, [0.0, 1.0, 0.0, 1.0]), "the green stroke stays: {ring:?}");
}

#[test]
fn a_stroked_shapes_mask_applies_to_fill_and_stroke_together() {
    let mut d = Document::new("t", Size::new(40, 40), ColorMode::Rgb, SampleType::U8);
    d.layers.clear();
    let vs = ShapeStroke { width: 4.0, align: StrokeAlign::Inside, paint: Fill::Solid(Color::rgb(0.0, 1.0, 0.0)), ..ShapeStroke::default() };
    let mut l = shape(10.0, 30.0, Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), Some(vs));
    let mut m = LayerMask::reveal_all();
    m.surface = photocraft_raster::Surface::with_default(PixelFormat::GRAY8, &[0.5]);
    l.mask = Some(m);
    let mut clip = Layer::raster("clip", PixelFormat::RGBA8);
    clip.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 40, 40), &[0.0, 0.0, 1.0, 1.0]);
    clip.clipped = true;
    d.layers.push(l.clone());
    d.layers.push(clip.clone());
    // On the vector stroke: the stroke's colour at the mask's 50 %, not 75 %.
    let p = px(&d, 12, 20);
    assert!(close4(p, [0.0, 1.0, 0.0, 0.5]), "{p:?}");
    // With effects too.
    l.effects.items = vec![Effect::ColorOverlay { common: FxCommon::new(BlendMode::Normal, 1.0), color: Color::rgb(1.0, 1.0, 1.0) }];
    d.layers = vec![l.clone()].into();
    let p = px(&d, 12, 20);
    assert!(close4(p, [0.0, 1.0, 0.0, 0.5]), "without clipped layers: {p:?}");
    d.layers = vec![l, clip].into();
    let p = px(&d, 12, 20);
    assert!(close4(p, [0.0, 1.0, 0.0, 0.5]), "{p:?}");
}

#[test]
fn gradient_stroke_spans_the_strokes_extent() {
    let mut d = doc(40, 40);
    let mut l = Layer::raster("sq", PixelFormat::RGBA8);
    l.surface_mut().unwrap().fill_rect(Rect::new(10, 10, 30, 30), &[1.0, 0.0, 0.0, 1.0]);
    let g = Gradient { stops: vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], angle: 90.0, ..Gradient::default() };
    l.effects.items = vec![stroke(4.0, StrokePosition::Outside, FxPaint::Gradient(g))];
    d.layers.push(l);
    // The frame is the square grown by 3 px (7..33), laid out like every linear gradient
    // (fill_layout::gradient_layout); the layer's own bounds would give other values.
    let t_in = |frame: Rect, x: i32, y: i32| {
        let (a, s, o) = crate::fill_layout::gradient_layout(GradientStyle::Linear, 90.0, 1.0, (0.0, 0.0), frame);
        effects::gradient_t(GradientStyle::Linear, a, s, false, o, frame, x as f32 + 0.5, y as f32 + 0.5)
    };
    let (stroke_frame, layer_frame) = (Rect::new(7, 7, 33, 33), Rect::new(10, 10, 30, 30));
    for y in [7, 9, 31, 32] {
        let p = px(&d, 20, y);
        assert!((p[0] - t_in(stroke_frame, 20, y)).abs() <= 0.01, "row {y}: {p:?}");
    }
    assert!((t_in(stroke_frame, 20, 9) - t_in(layer_frame, 20, 9)).abs() > 0.05);
}

/// Align with Layer off (#16766): the stroke's gradient leaves the stroke's extent and spans the
/// layer's effects frame instead, as an unaligned Gradient Overlay does.
#[test]
fn unaligned_gradient_stroke_spans_the_layer_frame() {
    let mut d = doc(40, 40);
    let mut l = Layer::raster("sq", PixelFormat::RGBA8);
    l.surface_mut().unwrap().fill_rect(Rect::new(10, 10, 30, 30), &[1.0, 0.0, 0.0, 1.0]);
    let g = Gradient { stops: vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], angle: 90.0, align: false, ..Gradient::default() };
    l.effects.items = vec![stroke(4.0, StrokePosition::Outside, FxPaint::Gradient(g.clone()))];
    d.layers.push(l);
    let unaligned: Vec<[f32; 4]> = [7, 9, 31, 32].iter().map(|&y| px(&d, 20, y)).collect();
    let mut aligned = d.clone();
    if let Some(Effect::Stroke(st)) = aligned.layers[1].effects.items.first_mut() {
        st.paint = FxPaint::Gradient(Gradient { align: true, ..g });
    }
    let t_in = |frame: Rect, x: i32, y: i32| {
        let (a, s, o) = crate::fill_layout::gradient_layout(GradientStyle::Linear, 90.0, 1.0, (0.0, 0.0), frame);
        effects::gradient_t(GradientStyle::Linear, a, s, false, o, frame, x as f32 + 0.5, y as f32 + 0.5)
    };
    let layer_frame = Rect::new(10, 10, 30, 30);
    for (p, y) in unaligned.iter().zip([7, 9, 31, 32]) {
        assert!((p[0] - t_in(layer_frame, 20, y)).abs() <= 0.01, "row {y}: {p:?}");
    }
    assert!((unaligned[1][0] - px(&aligned, 20, 9)[0]).abs() > 0.05, "turning Align with Layer on moves the gradient");
}

#[test]
fn several_strokes_stack_top_instance_first() {
    // Multiple instances: the first listed is on top; an outer wider stroke shows past it.
    let mut d = doc(60, 60);
    let mut l = Layer::raster("sq", PixelFormat::RGBA8);
    l.surface_mut().unwrap().fill_rect(Rect::new(20, 20, 40, 40), &[1.0, 0.0, 0.0, 1.0]);
    l.effects.items = vec![
        stroke(2.0, StrokePosition::Outside, FxPaint::Color(Color::rgb(0.0, 1.0, 0.0))),
        stroke(5.0, StrokePosition::Outside, blue()),
        stroke(2.0, StrokePosition::Inside, FxPaint::Color(Color::rgb(1.0, 1.0, 0.0))),
    ];
    d.layers.push(l);
    assert!(close4(px(&d, 19, 30), [0.0, 1.0, 0.0, 1.0]));
    assert!(close4(px(&d, 16, 30), [0.0, 0.0, 1.0, 1.0]));
    assert!(close4(px(&d, 20, 30), [1.0, 1.0, 0.0, 1.0]));
    assert!(close4(px(&d, 14, 30), [1.0; 4]));
}

#[test]
fn hairline_vector_stroke_keeps_the_files_edge_pixel_colour() {
    // The file's shape was snapped to whole pixels (Align Edges) with a 0.25 px stroke: its edge
    // pixels are opaque and mostly fill. Our path sits off the pixel grid, so our fill covers only
    // part of an edge pixel; fitting the stroke to the file's pixels must keep their colour there,
    // not paint the edge in the stroke's full colour. At every depth.
    for (sample, fmt, edge, fill) in [
        (SampleType::U8, PixelFormat::RGBA8, 0.86, 1.0),
        (SampleType::U16, PixelFormat::RGBA16, 0.86, 1.0),
        (SampleType::F32, PixelFormat::RGBA32F, 0.86, 1.0),
        (SampleType::F32, PixelFormat::RGBA32F, 2.0, 2.0),
    ] {
        let mut d = Document::with_background("t", Size::new(40, 40), ColorMode::Rgb, sample, Color::WHITE);
        let vs = ShapeStroke { width: 0.25, paint: Fill::Solid(Color::rgb(0.48, 0.48, 0.48)), ..ShapeStroke::default() };
        let path = Path::new(vec![Subpath::polygon(&[(10.3, 10.3), (29.7, 10.3), (29.7, 29.7), (10.3, 29.7)])]);
        let mut cache = photocraft_raster::Surface::new(fmt);
        cache.fill_rect(Rect::new(10, 10, 30, 30), &[edge, edge, edge, 1.0]);
        cache.fill_rect(Rect::new(11, 11, 29, 29), &[fill, fill, fill, 1.0]);
        let sh = ShapeLayer {
            path,
            fill: Some(Fill::Solid(Color::rgb(fill, fill, fill))),
            stroke: Some(vs),
            live: None,
            cache: Some(cache),
            psd_raw: None,
            ..ShapeLayer::default()
        };
        let mut l = Layer::new("shape", LayerContent::Shape(sh));
        // Any layer effect sends the shape through the fill/stroke split.
        l.effects.items = vec![Effect::default_drop_shadow()];
        d.layers.push(l);
        for (x, y) in [(10, 20), (29, 20), (20, 10), (20, 29)] {
            let p = px(&d, x, y);
            assert!(close4(p, [edge, edge, edge, 1.0]), "{sample:?} edge pixel ({x}, {y}): {p:?}");
        }
        // The interior keeps the fill.
        assert!(close4(px(&d, 20, 20), [fill, fill, fill, 1.0]), "{sample:?} {:?}", px(&d, 20, 20));
    }
}

#[test]
fn outside_stroke_on_raster_layer_does_not_paint_inside_opaque_pixels() {
    let mut d = doc(40, 40);
    let mut pixels = photocraft_raster::Surface::new(PixelFormat::RGBA8);
    pixels.fill_rect(Rect::new(15, 15, 25, 25), &[1.0, 0.0, 0.0, 1.0]);
    let mut l = Layer::new("raster", LayerContent::Raster(pixels));
    l.effects.items = vec![stroke(3.0, StrokePosition::Outside, blue())];
    d.layers.push(l);
    let center = px(&d, 20, 20);
    assert!(close4(center, [1.0, 0.0, 0.0, 1.0]), "interior must stay red, got: {center:?}");
    let stroke_pixel = px(&d, 13, 20);
    assert!(close4(stroke_pixel, [0.0, 0.0, 1.0, 1.0]), "outside stroke must be blue, got: {stroke_pixel:?}");
}

/// Beneath an opaque pixel the Outside stroke has no share, so a Multiply layer blended as a
/// group with its interior effects (where the layer's mode meets what lies beneath it inside the
/// style) multiplies the backdrop there, not the stroke colour (red × blue would be black), for a
/// raster layer and a filled shape alike.
#[test]
fn outside_stroke_under_multiply_layer_leaves_interior_to_backdrop() {
    let mut pixels = photocraft_raster::Surface::new(PixelFormat::RGBA8);
    pixels.fill_rect(Rect::new(15, 15, 25, 25), &[1.0, 0.0, 0.0, 1.0]);
    let layers = [("raster", Layer::new("raster", LayerContent::Raster(pixels))), ("shape", shape(15.0, 25.0, Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), None))];
    for (what, mut l) in layers {
        let mut d = doc(40, 40);
        l.blend = BlendMode::Multiply;
        l.advanced.blend_interior = true;
        l.effects.items = vec![stroke(3.0, StrokePosition::Outside, blue())];
        d.layers.push(l);
        let center = px(&d, 20, 20);
        assert!(close4(center, [1.0, 0.0, 0.0, 1.0]), "{what}: interior must be red × white, got: {center:?}");
        let stroke_pixel = px(&d, 13, 20);
        assert!(close4(stroke_pixel, [0.0, 0.0, 1.0, 1.0]), "{what}: outside stroke must be blue, got: {stroke_pixel:?}");
    }
}

#[test]
fn outside_stroke_on_zero_fill_raster_layer_keeps_interior_clear() {
    let mut d = Document::new("t", Size::new(40, 40), ColorMode::Rgb, SampleType::U8);
    let mut pixels = photocraft_raster::Surface::new(PixelFormat::RGBA8);
    pixels.fill_rect(Rect::new(15, 15, 25, 25), &[1.0, 0.0, 0.0, 1.0]);
    let mut l = Layer::new("raster", LayerContent::Raster(pixels));
    l.fill_opacity = 0.0;
    l.effects.items = vec![stroke(3.0, StrokePosition::Outside, blue())];
    d.layers.push(l);
    let center = px(&d, 20, 20);
    assert_eq!(center[3], 0.0, "interior with 0% fill must stay clear: {center:?}");
    let stroke_pixel = px(&d, 13, 20);
    assert!(close4(stroke_pixel, [0.0, 0.0, 1.0, 1.0]), "outside stroke must be blue: {stroke_pixel:?}");
}

#[test]
fn outside_stroke_on_partial_fill_raster_layer_keeps_interior_free_of_stroke() {
    let mut d = Document::new("t", Size::new(40, 40), ColorMode::Rgb, SampleType::U8);
    let mut pixels = photocraft_raster::Surface::new(PixelFormat::RGBA8);
    pixels.fill_rect(Rect::new(15, 15, 25, 25), &[1.0, 0.0, 0.0, 1.0]);
    let mut l = Layer::new("raster", LayerContent::Raster(pixels));
    l.fill_opacity = 0.5;
    l.effects.items = vec![stroke(3.0, StrokePosition::Outside, blue())];
    d.layers.push(l);
    let center = px(&d, 20, 20);
    assert!(close4(center, [1.0, 0.0, 0.0, 0.5]), "interior must be 50% red: {center:?}");
    let stroke_pixel = px(&d, 13, 20);
    assert!(close4(stroke_pixel, [0.0, 0.0, 1.0, 1.0]), "outside stroke must be blue: {stroke_pixel:?}");
}

/// An open line (no fill) with an outside stroke: the stroke fills the rest of every anti-aliased
/// edge pixel beneath the line, so the backdrop never shows between them (#9659). Rendered one
/// pixel at a time, as a tile would: the edge coverage comes from the whole layer.
#[test]
fn outside_stroke_fills_the_edge_pixels_beneath_an_unfilled_line() {
    let mut d = doc(80, 50);
    let red = ShapeStroke { width: 6.0, paint: Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), align: StrokeAlign::Center, ..ShapeStroke::default() };
    let path = Path::new(vec![Subpath::polyline(&[(5.0, 12.3), (40.0, 22.7), (75.0, 30.1)])]);
    let mut sh = ShapeLayer { path, fill: None, stroke: Some(red), live: None, cache: None, psd_raw: None, ..ShapeLayer::default() };
    sh.cache = Some(photocraft_vector::render_shape(&sh, PixelFormat::RGBA8, Rect::new(0, 0, 80, 50)));
    let mut layer = Layer::new("line", LayerContent::Shape(sh));
    layer.effects.items = vec![stroke(4.0, StrokePosition::Outside, FxPaint::Color(Color::rgb(0.1, 0.0, 0.0)))];
    d.layers.push(layer);
    let mut light = Vec::new();
    for y in 0..50 {
        for x in 8..72 {
            let xf = x as f32;
            let centre = if xf < 40.0 { 12.3 + (xf - 5.0) * 10.4 / 35.0 } else { 22.7 + (xf - 40.0) * 7.4 / 35.0 };
            // On the line and its stroke: red and the stroke's dark red have no green, the white backdrop does.
            let p = px(&d, x, y);
            if (y as f32 + 0.5 - centre).abs() < 3.6 && p[1] > 0.12 {
                light.push((x, y, p));
            }
        }
    }
    assert!(light.is_empty(), "the backdrop shows between the line and its stroke at {:?}", &light[..light.len().min(6)]);
}

/// A feathered vector mask on an unfilled line fades the line out in a soft ramp: that ramp is no
/// edge, so an outside stroke leaves the line's faded inside alone.
#[test]
fn outside_stroke_does_not_tint_the_feathered_mask_ramp_of_an_unfilled_line() {
    let mut d = doc(80, 50);
    let red = ShapeStroke { width: 10.0, paint: Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), align: StrokeAlign::Center, ..ShapeStroke::default() };
    let path = Path::new(vec![Subpath::polyline(&[(0.0, 25.0), (80.0, 25.0)])]);
    let mut sh = ShapeLayer { path, fill: None, stroke: Some(red), live: None, cache: None, psd_raw: None, ..ShapeLayer::default() };
    sh.cache = Some(photocraft_vector::render_shape(&sh, PixelFormat::RGBA8, Rect::new(0, 0, 80, 50)));
    let mut layer = Layer::new("line", LayerContent::Shape(sh));
    let reveal = Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 50.0), (0.0, 50.0)])]);
    let mut mask = photocraft_doc::vector::VectorMask::new(reveal);
    mask.feather = 6.0;
    layer.vector_mask = Some(mask);
    layer.effects.items = vec![stroke(3.0, StrokePosition::Outside, blue())];
    d.layers.push(layer);
    for x in 30..52 {
        let p = px(&d, x, 25);
        assert!(p[2] - p[1] < 0.02, "the stroke tints the line's faded inside at x={x}: {p:?}");
    }
}

/// #9048: an inverted shape fills on past the canvas, so its canvas border is no edge. With
/// Fill 0 % and an Outside stroke inside a group with an Outer Bevel, Photoshop strokes and bevels
/// only the hole; the canvas edges stay as the backdrop (black).
#[test]
fn inverted_shape_effects_have_no_edge_at_the_canvas_border() {
    let mut d = Document::with_background("t", Size::new(40, 40), ColorMode::Rgb, SampleType::U8, Color::BLACK);
    let mut l = shape(12.0, 28.0, Fill::Solid(Color::BLACK), None);
    if let LayerContent::Shape(sh) = &mut l.content {
        sh.path.inverted = true;
        sh.cache = Some(photocraft_vector::render_shape(sh, PixelFormat::RGBA8, Rect::new(0, 0, 40, 40)));
    }
    l.fill_opacity = 0.0;
    l.effects.items = vec![stroke(4.0, StrokePosition::Outside, FxPaint::Color(Color::BLACK))];
    let mut g = Layer::group("g", vec![l]);
    g.effects.items = vec![Effect::BevelEmboss(photocraft_doc::Bevel {
        enabled: true,
        style: photocraft_doc::BevelStyle::OuterBevel,
        technique: photocraft_doc::BevelTechnique::Smooth,
        depth: 1.5,
        up: true,
        size: 6.0,
        soften: 0.0,
        angle: 58.0,
        altitude: 25.0,
        use_global_light: false,
        gloss_contour: photocraft_doc::Contour::Linear,
        gloss_anti_alias: false,
        highlight: FxCommon::new(BlendMode::Screen, 0.75),
        highlight_color: Color::WHITE,
        shadow: FxCommon::new(BlendMode::Multiply, 0.75),
        shadow_color: Color::BLACK,
        contour: None,
        texture: None,
    })];
    d.layers.push(g);
    for (x, y) in [(20, 1), (20, 38), (1, 20), (38, 20), (38, 38), (1, 1)] {
        assert!(close4(px(&d, x, y), [0.0, 0.0, 0.0, 1.0]), "canvas edge ({x},{y}) lit: {:?}", px(&d, x, y));
    }
    // The hole's edge is still bevelled (the light comes from the upper right).
    let lit = (12..28).map(|x| px(&d, x, 10)[0]).fold(0.0f32, f32::max);
    assert!(lit > 0.2, "the hole's top edge is lit: {lit}");
}

/// An inverted shape's vector stroke under a partial layer mask: the effect shape is the mask ×
/// (fill ∪ stroke), the mask applied once. In the hole the fill is 0 and the stroke (at 50 %
/// opacity) 0.5, so at a 50 % mask the layer's alpha there is 0.25, not 0.3125.
#[test]
fn inverted_shapes_masked_vector_stroke_is_masked_once() {
    let mut d = Document::new("t", Size::new(40, 40), ColorMode::Rgb, SampleType::U8);
    d.layers.clear();
    let vs = ShapeStroke { width: 4.0, align: StrokeAlign::Outside, opacity: 0.5, paint: Fill::Solid(Color::rgb(0.0, 1.0, 0.0)), ..ShapeStroke::default() };
    let mut l = shape(10.0, 30.0, Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), Some(vs));
    if let LayerContent::Shape(sh) = &mut l.content {
        sh.path.inverted = true;
        sh.cache = Some(photocraft_vector::render_shape(sh, PixelFormat::RGBA8, Rect::new(0, 0, 40, 40)));
    }
    let mut m = LayerMask::reveal_all();
    m.surface = photocraft_raster::Surface::with_default(PixelFormat::GRAY8, &[0.5]);
    l.mask = Some(m);
    l.effects.items = vec![Effect::ColorOverlay { common: FxCommon::new(BlendMode::Normal, 1.0), color: Color::rgb(1.0, 1.0, 1.0) }];
    d.layers.push(l);
    let p = px(&d, 12, 20);
    assert!(close4(p, [0.0, 1.0, 0.0, 0.25]), "the stroke in the hole at the mask's 50 %: {p:?}");
}

/// An inverted shape's hole that crosses the canvas border, at a Density below 100 %: past the
/// canvas the fill's coverage is as soft as inside it, so the border isn't an edge of the hole.
/// At 0 % the fill covers the hole too: no Inside stroke anywhere; at 25 % the border of the hole
/// is stroked as the rest of it.
#[test]
fn soft_inverted_shapes_hole_has_no_edge_at_the_canvas_border() {
    for density in [0.0f32, 0.25] {
        let mut d = Document::with_background("t", Size::new(40, 40), ColorMode::Rgb, SampleType::U8, Color::BLACK);
        let mut path = Path::new(vec![Subpath::polygon(&[(12.0, -20.0), (28.0, -20.0), (28.0, 20.0), (12.0, 20.0)])]);
        path.inverted = true;
        let mut sh = ShapeLayer { path, fill: Some(Fill::Solid(Color::BLACK)), density, ..ShapeLayer::default() };
        sh.cache = Some(photocraft_vector::render_shape(&sh, PixelFormat::RGBA8, Rect::new(0, 0, 40, 40)));
        let mut l = Layer::new("shape", LayerContent::Shape(sh));
        l.fill_opacity = 0.0;
        l.effects.items = vec![stroke(4.0, StrokePosition::Inside, FxPaint::Color(Color::WHITE))];
        d.layers.push(l);
        let deep = px(&d, 20, 10);
        for y in [0, 1, 2] {
            let p = px(&d, 20, y);
            assert!(close4(p, deep), "density {density}: border pixel (20,{y}) {p:?} vs (20,10) {deep:?}");
        }
        if density == 0.0 {
            assert!(close4(deep, [0.0, 0.0, 0.0, 1.0]), "density 0 covers the hole: {deep:?}");
        }
    }
}

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

fn assert_pixels(d: &Document, expected: &[((i32, i32), [f32; 4])]) {
    for &((x, y), want) in expected {
        let got = px(d, x, y);
        assert!(close4(got, want), "({x},{y}): {got:?}, expected {want:?}");
    }
}

/// #9048 changes only inverted shapes: a plain shape that runs off the canvas keeps its effects as
/// before. Its fill reaches the canvas corner with no stroke there, and the Outside stroke follows
/// only the edges inside the canvas.
#[test]
fn normal_shape_at_the_canvas_edge_keeps_its_effects() {
    let mut d = doc(40, 40);
    let mut l = shape(-10.0, 14.0, Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), None);
    l.effects.items = vec![stroke(4.0, StrokePosition::Outside, blue())];
    d.layers.push(l);
    assert_pixels(
        &d,
        &[
            ((0, 0), RED),
            ((0, 7), RED),
            ((7, 0), RED),
            ((13, 13), RED),
            ((15, 0), BLUE),
            ((0, 15), BLUE),
            ((17, 7), BLUE),
            ((15, 15), BLUE),
            ((19, 7), WHITE),
            ((7, 19), WHITE),
            ((30, 30), WHITE),
        ],
    );
}

/// #9048 for an effect inside the shape: an inverted shape's Inside stroke runs around the hole,
/// within the fill, and not along the canvas border, where the fill goes on past the canvas.
#[test]
fn inverted_shapes_inside_stroke_has_no_edge_at_the_canvas_border() {
    let mut d = doc(40, 40);
    let mut l = shape(12.0, 28.0, Fill::Solid(Color::BLACK), None);
    if let LayerContent::Shape(sh) = &mut l.content {
        sh.path.inverted = true;
        sh.cache = Some(photocraft_vector::render_shape(sh, PixelFormat::RGBA8, Rect::new(0, 0, 40, 40)));
    }
    l.effects.items = vec![stroke(3.0, StrokePosition::Inside, blue())];
    d.layers.push(l);
    assert_pixels(
        &d,
        &[
            // The canvas border is fill, not stroke.
            ((0, 0), BLACK),
            ((20, 0), BLACK),
            ((20, 1), BLACK),
            ((0, 20), BLACK),
            ((39, 20), BLACK),
            ((20, 39), BLACK),
            ((39, 39), BLACK),
            // The stroke rings the hole, inside the fill; the hole shows the backdrop.
            ((10, 20), BLUE),
            ((29, 20), BLUE),
            ((20, 10), BLUE),
            ((20, 29), BLUE),
            ((6, 20), BLACK),
            ((20, 20), WHITE),
        ],
    );
}

/// An inverted shape whose layer mask stops short of the canvas border: the layer doesn't reach the
/// border, so the Outside stroke runs around the mask's edge (and into the hole), and the canvas
/// border stays the backdrop.
#[test]
fn inverted_shape_masked_short_of_the_border_strokes_the_mask_edge() {
    let mut d = doc(40, 40);
    let mut l = shape(14.0, 26.0, Fill::Solid(Color::BLACK), None);
    if let LayerContent::Shape(sh) = &mut l.content {
        sh.path.inverted = true;
        sh.cache = Some(photocraft_vector::render_shape(sh, PixelFormat::RGBA8, Rect::new(0, 0, 40, 40)));
    }
    let mut m = LayerMask::hide_all();
    for y in 6..34 {
        for x in 6..34 {
            m.surface.write_pixel(x, y, &[1.0]);
        }
    }
    l.mask = Some(m);
    l.effects.items = vec![stroke(3.0, StrokePosition::Outside, blue())];
    d.layers.push(l);
    assert_pixels(
        &d,
        &[
            ((0, 0), WHITE),
            ((20, 0), WHITE),
            ((1, 20), WHITE),
            ((39, 20), WHITE),
            ((20, 39), WHITE),
            ((4, 20), BLUE),
            ((35, 20), BLUE),
            ((20, 4), BLUE),
            ((10, 20), BLACK),
            ((15, 20), BLUE),
            ((20, 20), WHITE),
        ],
    );
}

/// #24131: the issue's 40 × 200 document with a white rectangle at y 170..190 under a 5 px Inside
/// gradient stroke (Linear 90°, Align with Layer on, black to (151, 36, 34)) on `holder`.
fn tall_stroke_doc(holder: impl FnOnce(Layer, Effect) -> Layer) -> Document {
    let mut d = doc(40, 200);
    let mut rect = Layer::raster("rect", PixelFormat::RGBA8);
    rect.surface_mut().unwrap().fill_rect(Rect::new(5, 170, 35, 190), &[1.0, 1.0, 1.0, 1.0]);
    let g = Gradient {
        stops: vec![(0.0, Color::BLACK), (1.0, Color::rgb(151.0 / 255.0, 36.0 / 255.0, 34.0 / 255.0))],
        angle: 90.0,
        align: true,
        ..Gradient::default()
    };
    d.layers.push(holder(rect, stroke(5.0, StrokePosition::Inside, FxPaint::Gradient(g))));
    d
}

/// Red at `(x, y)` of the 90° black-to-red stroke gradient laid out in `frame`.
fn tall_stroke_red(frame: Rect, x: i32, y: i32) -> f32 {
    let (a, s, o) = crate::fill_layout::gradient_layout(GradientStyle::Linear, 90.0, 1.0, (0.0, 0.0), frame);
    effects::gradient_t(GradientStyle::Linear, a, s, false, o, frame, x as f32 + 0.5, y as f32 + 0.5) * 151.0 / 255.0
}

#[test]
fn gradient_stroke_on_a_group_spans_the_canvas() {
    // The reference application lays a plain group's gradient stroke over the document canvas, not
    // over its children's bounds: the stroke's top edge near the canvas bottom is nearly black.
    let d = tall_stroke_doc(|rect, st| {
        let mut g = Layer::group("group", vec![rect]);
        g.effects.items = vec![st];
        g
    });
    let (canvas, children) = (Rect::new(0, 0, 40, 200), Rect::new(5, 170, 35, 190));
    for y in [170, 174, 185, 189] {
        let p = px(&d, 20, y);
        assert!((p[0] - tall_stroke_red(canvas, 20, y)).abs() <= E, "row {y}: {p:?}");
    }
    let p = px(&d, 20, 170);
    assert!(p[0] < 0.2 && (tall_stroke_red(children, 20, 170) - p[0]).abs() > 0.3, "the children's frame would be red: {p:?}");
}

#[test]
fn a_raster_proxy_keeps_its_group_stroke_frame_without_reusing_the_wrong_cache() {
    let d = tall_stroke_doc(|rect, st| {
        let mut group = Layer::group("group", vec![rect]);
        group.effects.items = vec![st];
        group
    });
    let group = &d.layers[1];
    let mut proxy = group.clone();
    proxy.content = group.children().unwrap()[0].content.clone();
    let mut preview = Document::new("preview", photocraft_geom::Size::new(40, 195), d.mode, d.depth);
    preview.layers.push(proxy);
    let area = Rect::from_xywh(20, 170, 1, 1);
    let own = render(&preview, area).px[0];
    let original = render(&d, area).px[0];
    assert!((own[0] - original[0]).abs() > 0.3);
    let from_group = crate::render_with_proxy_group_strokes(&preview, area, &[group.id], d.bounds()).px[0];
    assert!(from_group.iter().zip(original).all(|(a, b)| (a - b).abs() <= E));
    assert_eq!(render(&preview, area).px[0], own, "the proxy frame must not leak into an ordinary render");
}

#[test]
fn a_dehaze_layer_over_a_raster_proxy_finds_the_haze_colour_of_the_group() {
    // The stroke is the brightest thing here, so its frame decides the haze colour.
    let mut d = tall_stroke_doc(|mut rect, st| {
        rect.surface_mut().unwrap().fill_rect(Rect::new(5, 170, 35, 190), &[0.02, 0.02, 0.02, 1.0]);
        let mut group = Layer::group("group", vec![rect]);
        group.effects.items = vec![st];
        group
    });
    d.layers.remove(0);
    let group = d.layers[0].clone();
    let mut proxy = group.clone();
    proxy.content = group.children().unwrap()[0].content.clone();
    let mut preview = Document::new("preview", photocraft_geom::Size::new(40, 195), d.mode, d.depth);
    preview.layers.push(proxy);
    let dehaze = Layer::new("Dehaze", LayerContent::Adjustment(photocraft_doc::Adjustment::ClarityDehaze { clarity: 0.0, dehaze: 60.0 }));
    d.layers.push(dehaze.clone());
    preview.layers.push(dehaze);
    let area = Rect::from_xywh(20, 170, 1, 1);
    let original = render(&d, area).px[0];
    // The ordinary render first: the haze colour it leaves behind is of the other frame.
    let own = render(&preview, area).px[0];
    let from_group = crate::render_with_proxy_group_strokes(&preview, area, &[group.id], d.bounds()).px[0];
    assert!(from_group.iter().zip(original).all(|(a, b)| (a - b).abs() <= E), "{from_group:?} against {original:?}");
    assert_eq!(render(&preview, area).px[0], own, "nor does the proxy's haze colour stay for an ordinary render");
}

#[test]
fn gradient_stroke_on_a_pixel_layer_or_an_artboard_keeps_its_own_frame() {
    // The same stroke on the rectangle's pixel layer spans the rectangle, as before.
    let d = tall_stroke_doc(|mut rect, st| {
        rect.effects.items = vec![st];
        rect
    });
    let children = Rect::new(5, 170, 35, 190);
    for y in [170, 189] {
        let p = px(&d, 20, y);
        assert!((p[0] - tall_stroke_red(children, 20, y)).abs() <= E, "pixel layer row {y}: {p:?}");
    }
    // An artboard keeps today's frame (the issue measures plain groups only).
    let d = tall_stroke_doc(|rect, st| {
        let mut g = Layer::group("board", vec![rect]);
        if let LayerContent::Group(grp) = &mut g.content {
            grp.artboard = Some(photocraft_doc::Artboard::new(Rect::new(0, 100, 40, 200)));
        }
        g.effects.items = vec![st];
        g
    });
    let Effect::Stroke(st) = &d.layers[1].effects.items[0] else { panic!("the artboard holds the stroke") };
    assert_eq!(crate::stroke_frame(&d, &d.layers[1], st), Some(children), "artboard frame");
    let p = px(&d, 20, 170);
    assert!((p[0] - tall_stroke_red(children, 20, 170)).abs() <= E, "artboard: {p:?}");
}

/// A feathered fill has no hard edge to fill beneath: an outside stroke leaves its soft ramp alone.
#[test]
fn outside_stroke_does_not_show_through_a_feathered_fill() {
    let mut d = doc(120, 120);
    let path = Path::new(vec![Subpath::polygon(&[(30.0, 30.0), (90.0, 30.0), (90.0, 90.0), (30.0, 90.0)])]);
    let mut sh = ShapeLayer { path, fill: Some(Fill::Solid(Color::BLACK)), feather: 6.0, ..ShapeLayer::default() };
    sh.cache = Some(photocraft_vector::render_shape(&sh, PixelFormat::RGBA8, Rect::new(0, 0, 120, 120)));
    let mut layer = Layer::new("soft", LayerContent::Shape(sh));
    layer.effects.items = vec![stroke(3.0, StrokePosition::Outside, FxPaint::Color(Color::rgb(1.0, 0.0, 0.0)))];
    d.layers.push(layer);
    for x in [26, 30, 34] {
        let p = px(&d, x, 60);
        assert!(p[0] - p[1] < 0.02, "the stroke tints the soft edge at x={x}: {p:?}");
    }
}

fn add_pattern_stroke(d: &mut Document, align: StrokeAlign, patterned_fill: bool) {
    let mut tile = photocraft_raster::Surface::new(PixelFormat::RGBA8);
    tile.fill_rect(Rect::new(0, 0, 1, 1), &[0.0, 0.0, 1.0, 1.0]);
    tile.fill_rect(Rect::new(1, 0, 2, 1), &[0.0, 1.0, 0.0, 1.0]);
    let pattern = photocraft_doc::Pattern::new("stripes", tile, 2, 1);
    let paint = Fill::Pattern { name: pattern.name.clone(), id: pattern.id.clone(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) };
    d.patterns.push(pattern);
    let fill = if patterned_fill { paint.clone() } else { Fill::Solid(Color::rgb(1.0, 0.0, 0.0)) };
    let stroke = ShapeStroke { width: 4.0, align, paint, ..ShapeStroke::default() };
    let path = Path::new(vec![Subpath::polygon(&[(10.0, 10.0), (30.0, 10.0), (30.0, 30.0), (10.0, 30.0)])]);
    let mut sh = ShapeLayer { path, fill: Some(fill), stroke: Some(stroke), ..ShapeLayer::default() };
    sh.cache = Some(shape_paint::render_shape(d, &sh, d.pixel_format(), d.bounds()));
    d.layers.push(Layer::new("shape", LayerContent::Shape(sh)));
}

#[test]
fn pattern_stroke_survives_zero_fill_on_both_sides_of_the_path() {
    for patterned in [false, true] {
        for (align, start) in [(StrokeAlign::Inside, 10), (StrokeAlign::Center, 8), (StrokeAlign::Outside, 6)] {
            let mut d = doc(40, 40);
            add_pattern_stroke(&mut d, align, patterned);
            let before = render(&d, d.bounds());
            d.layers[1].fill_opacity = 0.0;
            let after = render(&d, d.bounds());
            assert!(close4(after.px[20 * 40 + 20], [1.0; 4]));
            for x in start..start + 4 {
                let i = 20 * 40 + x;
                assert!(!close4(before.px[i], [1.0; 4]));
                assert!(close4(after.px[i], before.px[i]), "{align:?}, pattern fill {patterned}, x={x}: {:?} vs {:?}", after.px[i], before.px[i]);
            }
        }
    }
}

#[test]
fn pattern_stroke_stays_above_clipped_pixels_and_interior_effects() {
    let mut d = doc(40, 40);
    add_pattern_stroke(&mut d, StrokeAlign::Inside, true);
    let edge = px(&d, 10, 20);
    let mut clip = Layer::raster("clip", PixelFormat::RGBA8);
    clip.surface_mut().unwrap().fill_rect(d.bounds(), &[1.0, 0.0, 0.0, 1.0]);
    clip.clipped = true;
    d.layers.push(clip);
    assert!(close4(px(&d, 20, 20), [1.0, 0.0, 0.0, 1.0]));
    assert!(close4(px(&d, 10, 20), edge));
    d.layers.pop();
    d.layers[1].effects.items = vec![Effect::ColorOverlay { common: FxCommon::new(BlendMode::Normal, 1.0), color: Color::BLACK }];
    assert!(close4(px(&d, 20, 20), [0.0, 0.0, 0.0, 1.0]));
    assert!(close4(px(&d, 10, 20), edge));
}

#[test]
fn pattern_stroke_cache_distinguishes_same_id_with_different_pixels() {
    let mut d = doc(40, 40);
    add_pattern_stroke(&mut d, StrokeAlign::Inside, false);
    d.layers[1].fill_opacity = 0.0;
    let first = px(&d, 10, 20);
    d.patterns[0].surface.fill_rect(Rect::new(0, 0, 2, 1), &[0.0, 0.0, 0.0, 0.5]);
    let second = px(&d, 10, 20);
    assert!(!close4(first, second));
    assert!(close4(second, [0.5, 0.5, 0.5, 1.0]), "{second:?}");
}

#[test]
fn pattern_stroke_keeps_its_inks_across_cmyk_tiles() {
    let mut d = Document::new("inks", Size::new(40, 40), ColorMode::Cmyk, SampleType::U8);
    add_pattern_stroke(&mut d, StrokeAlign::Inside, false);
    let before = cmyk::render_cmyk(&d, d.bounds()).unwrap();
    d.layers[0].fill_opacity = 0.0;
    let after = cmyk::render_cmyk_tiled(&d, d.bounds(), 11).unwrap();
    assert_eq!(after.px[20 * 40 + 20][4], 0.0);
    for x in 10..14 {
        let i = 20 * 40 + x;
        assert!(before.px[i][4] > 0.0);
        assert_eq!(after.px[i], before.px[i]);
    }
}

#[test]
fn cmyk_strokes_share_the_prepared_pattern() {
    use crate::pattern::{PREPARED_PATTERN_BYTES, PreparedPatterns};
    use crate::shape_split::RenderCmykShapes;
    use std::sync::Arc;

    let mut d = Document::new("inks", Size::new(40, 40), ColorMode::Cmyk, SampleType::U8);
    add_pattern_stroke(&mut d, StrokeAlign::Inside, false);
    let patterns = PreparedPatterns::new(&d.patterns, PREPARED_PATTERN_BYTES).in_doc(&d);
    let tile = patterns.get(&d.patterns[0].id, "").unwrap();
    let shapes = RenderCmykShapes::default();
    let LayerContent::Shape(first) = &d.layers[0].content else { panic!("expected a stroked shape") };
    let second = first.clone();
    for shape in [first, &second] {
        let refs = Arc::strong_count(&tile);
        let _ = shapes.split(shape, d.bounds(), d.bounds(), SampleType::U8, &patterns);
        assert!(Arc::strong_count(&tile) > refs, "each compiled stroke should reuse the prepared pixels");
    }
}

#[test]
fn cmyk_strokes_release_pattern_pixels_past_the_render_budget() {
    use crate::pattern::PreparedPatterns;
    use crate::shape_split::RenderCmykShapes;
    use std::sync::Arc;

    let mut d = Document::new("inks", Size::new(40, 40), ColorMode::Cmyk, SampleType::U8);
    add_pattern_stroke(&mut d, StrokeAlign::Inside, false);
    let patterns = PreparedPatterns::new(&d.patterns, 0).in_doc(&d);
    let shapes = RenderCmykShapes::default();
    let LayerContent::Shape(sh) = &d.layers[0].content else { panic!("expected a stroked shape") };
    for _ in 0..2 {
        let tile = patterns.get(&d.patterns[0].id, "").unwrap();
        let weak = Arc::downgrade(&tile);
        let (_, stroke) = shapes.split(sh, d.bounds(), d.bounds(), SampleType::U8, &patterns);
        assert!(!stroke.content_bounds().is_empty());
        drop(tile);
        assert!(weak.upgrade().is_none(), "an uncached stroke tile must not live for the rest of the render");
    }
}
