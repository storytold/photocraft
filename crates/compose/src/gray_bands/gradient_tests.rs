//! #19069: render-only prepared gradients preserve ordinary ramp and cache semantics.
use super::*;
use crate::gradient_fill::Ramp;
use craft_cms::{Builtin, Intent};
use photocraft_color::{Color, SampleType};
use photocraft_doc::{FillCache, GradientStyle};
use photocraft_geom::Size;

fn fill(style: GradientStyle) -> Fill {
    let mut fill =
        Fill::gradient(vec![(1.0, Color::gray(0.9)), (0.0, Color::gray(0.1)), (0.4, Color::gray(0.3)), (0.4, Color::gray(0.6))], 27.0, 83.0, style, true);
    if let Fill::Gradient { midpoints, opacity_stops, offset, dither, .. } = &mut fill {
        *midpoints = vec![0.3, 0.7, 0.6];
        *opacity_stops = vec![(1.0, 0.4), (0.0, 0.9), (0.4, 0.7), (0.4, 0.5)];
        *offset = (0.1, -0.2);
        *dither = true;
    }
    fill
}

#[test]
fn fallible_ramp_matches_stable_stop_order_and_checks_peak_budget() {
    let fill = fill(GradientStyle::Linear);
    let bytes = Ramp::preparation_bytes(&fill).unwrap();
    assert!(matches!(Ramp::try_new(&fill, bytes - 1), Err(AllocationError::NotEnoughMemory { .. })));
    let actual = Ramp::try_new(&fill, bytes).unwrap().unwrap();
    let expected = Ramp::new(&fill).unwrap();
    for position in [-0.1, 0.0, 0.1, 0.3999, 0.4, 0.4001, 0.7, 1.0, 1.1] {
        assert_eq!(actual.sample(position), expected.sample(position));
    }
    assert!(Ramp::try_new(&Fill::Solid(Color::BLACK), 0).unwrap().is_none());
}

#[test]
fn borrowed_ramp_matches_existing_geometry_dither_and_quantization() {
    let rect = Rect::new(-3, 2, 34, 19);
    let frame = Rect::new(-5, -7, 40, 23);
    for style in [GradientStyle::Linear, GradientStyle::Radial, GradientStyle::Angle, GradientStyle::Reflected, GradientStyle::Diamond] {
        let fill = fill(style);
        let ramp = Ramp::try_new(&fill, Ramp::preparation_bytes(&fill).unwrap()).unwrap().unwrap();
        for quantum in [None, Some(255.0), Some(65535.0)] {
            let expected = crate::gradient_fill::render_quantized(&fill, rect, frame, quantum);
            let mut actual = vec![[0.0; 4]; expected.len()];
            crate::gradient_fill::render_prepared_into(&fill, &ramp, rect, frame, quantum, &mut actual);
            assert_eq!(actual, expected, "{style:?} {quantum:?}");
        }
    }
}

#[test]
fn prepared_projection_requires_exact_layer_identity_and_unique_sorted_entries() {
    let mut doc = Document::new("Native gradient", Size::new(8, 8), ColorMode::Cmyk, SampleType::U8);
    let layer = Layer::new("Gradient", LayerContent::Fill(fill(GradientStyle::Linear)));
    let id = layer.id;
    doc.layers.push(layer);
    let prepared = |id| PreparedGradient::try_new(id, fill(GradientStyle::Linear), false, 4096).unwrap().unwrap();
    assert!(!supports(&doc));
    assert!(supports_gradient_sources(&doc));
    assert!(supports_with_gradients(&doc, &[prepared(id)]));
    assert!(!supports_with_gradients(&doc, &[prepared(LayerId(id.0 + 1))]));
    assert!(!supports_with_gradients(&doc, &[prepared(id), prepared(id)]));
    assert!(!supports_with_gradients(&doc, &[prepared(LayerId(id.0 + 1)), prepared(id)]));
    doc.layers.push(Layer::new(
        "Pattern fill",
        LayerContent::Fill(Fill::Pattern { name: "Missing".into(), id: String::new(), scale: 100.0, angle: 0.0, link: true, phase: (0.0, 0.0) }),
    ));
    assert!(supports_gradient_sources(&doc));
    assert!(supports_with_gradients(&doc, &[prepared(id)]));
}

#[test]
fn prepared_cache_decision_preserves_native_invalidation_and_foreign_retention() {
    let transform = Transform::new(Builtin::CoatedCmyk.profile(), Builtin::DotGain20Compat.profile(), Intent::RelativeColorimetric, true).unwrap();
    for keep_cache in [false, true] {
        let mut doc = Document::new("Native gradient", Size::new(8, 8), ColorMode::Cmyk, SampleType::U16);
        let projected = fill(GradientStyle::Linear);
        let mut original = projected.clone();
        if !keep_cache && let Fill::Gradient { stops, .. } = &mut original {
            for (_, color) in stops {
                *color = Color { mode: ColorMode::Cmyk, c: [0.7, 0.2, 0.1, 0.15], alpha: 0.8 };
            }
        }
        let mut layer = Layer::new("Gradient", LayerContent::Fill(original.clone()));
        let mut cache = Surface::new(doc.pixel_format());
        cache.fill_rect(doc.bounds(), &[0.2, 0.3, 0.4, 0.1, 0.6]);
        layer.fill_cache = Some(FillCache { fill: original, surface: cache.clone() });
        let prepared = PreparedGradient::try_new(layer.id, projected.clone(), keep_cache, 4096).unwrap().unwrap();
        doc.layers.push(layer);
        let mut expected = Document::new("Gray gradient", doc.size, ColorMode::Grayscale, doc.depth);
        let expected_layer = if keep_cache {
            let native = cache.pixel(0, 0);
            let mut gray = [0.0; 2];
            transform.convert_f32(&native, 5, &mut gray, 2, true).unwrap();
            let mut layer = Layer::raster("Converted cache", expected.pixel_format());
            layer.surface_mut().unwrap().fill_rect(expected.bounds(), &gray);
            layer
        } else {
            Layer::new("Converted fill", LayerContent::Fill(projected))
        };
        expected.layers.push(expected_layer);
        let mut actual = Vec::new();
        render_with_gradients(&doc, doc.bounds(), 1, &transform, &[prepared], |band| {
            actual.extend_from_slice(&band.px);
            Ok::<_, ()>(())
        })
        .unwrap();
        let mut oracle = Vec::new();
        crate::try_render_bands(&expected, expected.bounds(), 1, |band| {
            oracle.extend_from_slice(&band.px);
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(actual, oracle, "cache retained: {keep_cache}");
    }
}
