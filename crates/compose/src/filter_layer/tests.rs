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

/// A renderer error surfaces through a fallible allocator instead of silently leaving the
/// backdrop unchanged, while `Ok(None)` still means "no effect".
#[test]
fn a_failing_filter_propagates_through_fallible_render() {
    struct Stub(Result<(), &'static str>);
    impl super::FilterLayerRenderer for Stub {
        fn reach(&self, _filter: &FilterLayer, _canvas: Rect) -> Option<i32> {
            Some(0)
        }
        fn apply(&self, _filter: &FilterLayer, _input: &crate::Buffer, _canvas: Rect) -> Result<Option<crate::Buffer>, String> {
            self.0.map(|()| None).map_err(str::to_string)
        }
    }
    let d = Document::with_background("err", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let patterns = crate::pattern::PreparedPatterns::new(&d.patterns, crate::pattern::PREPARED_PATTERN_BYTES).in_doc(&d);
    let cx = crate::ctx::Ctx::for_doc(&d, &patterns);
    let backdrop = crate::Buffer::filled(d.bounds(), [1.0; 4]);
    let stack = super::Stack { below: &[], start: &backdrop, scope: crate::advanced::Scope::ROOT };
    let filter = FilterLayer { command: "filter.blur.gaussianBlur".into(), params: Default::default() };

    let failing = Stub(Err("filter denied"));
    assert_eq!(
        super::filtered_with(&filter, &failing, stack, &backdrop, &cx, &crate::render::FallibleRenderAlloc),
        Err(crate::RenderError::Filter("filter denied".into()))
    );
    assert_eq!(super::filtered_with(&filter, &failing, stack, &backdrop, &cx, &crate::InfallibleBufferAlloc), Ok(None));

    let skipped = Stub(Ok(()));
    assert_eq!(super::filtered_with(&filter, &skipped, stack, &backdrop, &cx, &crate::render::FallibleRenderAlloc), Ok(None));
}
