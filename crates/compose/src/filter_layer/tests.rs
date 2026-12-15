//! Filter layers in the compositor alone: no renderer is installed in this crate's tests, so a
//! filter layer's filter never runs here.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, FilterLayer, Layer, LayerContent, Rect, Size};

/// A filter layer whose filter can't run still carries the layers clipped to it: they show atop
/// its unchanged backdrop, as on an adjustment layer that changes nothing.
#[test]
fn layers_clipped_to_a_filter_that_does_not_run_still_show() {
    let mut d = Document::with_background("clipped", Size::new(16, 16), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let filter = Layer::new("Blur", LayerContent::Filter(FilterLayer { command: "filter.blur.gaussianBlur".into(), params: Default::default() }));
    let mut red = Layer::raster("Red", d.pixel_format());
    if let Some(s) = red.surface_mut() {
        s.fill_rect(Rect::new(0, 0, 16, 16), &photocraft_raster::from_rgba(&d.pixel_format(), [1.0, 0.0, 0.0, 1.0]));
    }
    red.clipped = true;
    d.layers.push(filter);
    d.layers.push(red);
    let out = crate::render(&d, d.bounds());
    let p = out.get(8, 8);
    assert!(p[0] > 0.9 && p[1] < 0.1 && p[2] < 0.1, "the clipped red layer shows: {p:?}");
}

/// Blend If that hides a filter layer everywhere leaves a 32-bit backdrop exactly as it was, values
/// past white included: hiding the layer must not clip the backdrop to 0..1.
#[test]
fn a_filter_hidden_by_blend_if_keeps_a_32_bit_backdrop_past_white() {
    let mut d = Document::with_background("hdr", Size::new(16, 16), ColorMode::Rgb, SampleType::F32, Color::WHITE);
    let mut bright = Layer::raster("Bright", d.pixel_format());
    if let Some(s) = bright.surface_mut() {
        s.fill_rect(Rect::new(0, 0, 16, 16), &photocraft_raster::from_rgba(&d.pixel_format(), [2.0, 2.0, 2.0, 1.0]));
    }
    d.layers.push(bright);
    let without = crate::render(&d, d.bounds()).get(8, 8);
    assert!(without[0] > 1.0, "the backdrop is past white to begin with: {without:?}");
    let mut filter = Layer::new("Blur", LayerContent::Filter(FilterLayer { command: "filter.blur.gaussianBlur".into(), params: Default::default() }));
    // Underlying Gray: nothing blends (black and white points both at 254, the backdrop reads 255).
    filter.blend_if.set(0, [photocraft_doc::BlendRange::FULL, photocraft_doc::BlendRange { black: [0, 0], white: [254, 254] }]);
    d.layers.push(filter);
    let with = crate::render(&d, d.bounds()).get(8, 8);
    assert_eq!(with, without, "a filter that Blend If hides changes nothing");
}
