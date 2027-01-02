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

#[test]
fn zero_fill_keeps_a_blur_from_changing_coverage_in_special_blends() {
    use crate::{Buffer, Ctx, InfallibleBufferAlloc, pattern};

    let doc = Document::new("edge", Size::new(2, 1), ColorMode::Rgb, SampleType::U8);
    let patterns = pattern::PreparedPatterns::new(&[], pattern::PREPARED_PATTERN_BYTES);
    let cx = Ctx::for_doc(&doc, &patterns);
    let mut filter = Layer::new("Blur", LayerContent::Filter(FilterLayer { command: "filter.blur.gaussianBlur".into(), params: Default::default() }));
    // Feed the compositor a blur of a red edge, with alpha spread onto the clear side.
    let mut edge = Buffer::transparent(doc.bounds());
    edge.px[0] = [1.0, 0.0, 0.0, 1.0];
    let mut blur = Buffer::filled(doc.bounds(), [1.0, 0.0, 0.0, 0.25]);
    blur.px[0][3] = 0.75;
    let blend = |layer: &Layer| {
        let mut out = edge.clone();
        let mask = crate::mask_vals(layer, doc.bounds(), &cx);
        super::blend_adjusted_with(layer, &[], blur.clone(), mask, &mut out, &cx, &InfallibleBufferAlloc).unwrap();
        out
    };
    for mode in [photocraft_color::BlendMode::Difference, photocraft_color::BlendMode::HardMix] {
        filter.blend = mode;
        for mask in [None, Some(photocraft_doc::LayerMask::reveal_all())] {
            filter.mask = mask;
            filter.fill_opacity = 1.0;
            assert!(blend(&filter).px[1][3] > 0.0, "{mode:?}: full Fill spreads the edge");
            filter.fill_opacity = 0.0;
            assert_eq!(blend(&filter), edge, "{mode:?}: zero Fill leaves the edge alone");
        }
    }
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

/// A filter layer above spreads what changes in a layer beneath it: the hover preview's area is
/// not bounded to the layer's own pixels then.
#[test]
fn a_filter_layer_above_unbounds_what_a_layer_changes() {
    let mut d = Document::with_background("bounds", Size::new(16, 16), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut dot = Layer::raster("Dot", d.pixel_format());
    if let Some(s) = dot.surface_mut() {
        s.fill_rect(Rect::new(2, 2, 4, 4), &photocraft_raster::from_rgba(&d.pixel_format(), [1.0, 0.0, 0.0, 1.0]));
    }
    let id = dot.id;
    d.layers.push(dot);
    let own = crate::layer_change_bounds(&d, id).expect("bounded without a filter layer");
    assert!(!own.is_empty() && own.width() < 16);
    d.layers.push(Layer::new("Blur", LayerContent::Filter(FilterLayer { command: "filter.blur.gaussianBlur".into(), params: Default::default() })));
    assert_eq!(crate::layer_change_bounds(&d, id), None);
}

/// A thread waiting inside one filter layer's input can run another tile's rayon job: that tile
/// starts at nesting 0, or it would leave out layers a deep nesting skips and its pixels would
/// depend on the thread. Afterwards the waiting filter has its own nesting back.
#[test]
fn a_tile_does_not_inherit_the_nesting_of_its_thread() {
    let nested = || super::NESTED.with(std::cell::Cell::get);
    let _waiting = super::Nesting::set(super::MAX_NESTED);
    let in_tile = crate::render::in_blend_space(false, false, false, nested);
    assert_eq!((in_tile, nested()), (0, super::MAX_NESTED));
}
