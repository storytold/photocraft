//! A filter layer (#11408) keeps its filter, its parameters and its layer settings through a
//! `.pcraft` round trip, at the top level and inside a group.

use photocraft_color::{BlendMode, ColorMode, SampleType};
use photocraft_doc::{Document, FilterLayer, Layer, LayerContent, LayerMask, Size};
use photocraft_format::*;
use serde_json::json;

fn filter_layer(name: &str, command: &str, params: serde_json::Value) -> Layer {
    Layer::new(name, LayerContent::Filter(FilterLayer { command: command.into(), params }))
}

#[test]
fn filter_layers_round_trip_through_pcraft() {
    for depth in SampleType::ALL {
        let mut doc = Document::new("Filter layers", Size::new(8, 6), ColorMode::Rgb, depth);
        let mut pixels = Layer::raster("Pixels", doc.pixel_format());
        pixels.surface_mut().unwrap().write_pixel(2, 3, &[1.0, 0.5, 0.25, 1.0]);
        let mut blur = filter_layer("Gaussian Blur", "filter.blur.gaussianBlur", json!({"radius": 2.5}));
        blur.opacity = 0.6;
        blur.blend = BlendMode::Screen;
        let mut coverage = photocraft_raster::Surface::new(photocraft_color::PixelFormat::new(ColorMode::Grayscale, depth, false));
        coverage.write_pixel(1, 1, &[0.5]);
        blur.mask = Some(LayerMask { surface: coverage, enabled: true, linked: true, density: 1.0, feather: 0.0 });
        let noise = filter_layer("Add Noise", "filter.noise.addNoise", json!({"amount": 20, "distribution": "gaussian", "seed": 7}));
        doc.layers.push(Layer::group("Group", vec![pixels, blur]));
        doc.layers.push(noise);
        let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
        assert_eq!(load_from_bytes(&bytes).unwrap(), doc, "{depth:?}");
    }
}
