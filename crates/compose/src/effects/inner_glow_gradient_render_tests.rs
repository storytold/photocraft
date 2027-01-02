//! #14923: a gradient Inner Glow colours the whole layer.
//!
//! Test document: 400 x 300 px, 72 ppi, RGB 8 bit, white Background, pixel layer "Shape" with an
//! orange (255,128,0) rectangle at x 100..299, y 75..224. Inner Glow Normal 100 %, Softer, Size 10,
//! Range 50 %, Contour Linear. The reference application takes the gradient position from the
//! glow strength (the left stop at the full-glow edge, the right stop in the interior) and the
//! glow's alpha from the gradient's own opacity, so the gradient covers the layer from edge to
//! centre. The Method (#14921) and the exact position profile are not covered here.

use super::{Contour, Effect, FxPaint, Glow, GlowSource, GlowTechnique};
use photocraft_color::{BlendMode, Color, ColorMode, SampleType};
use photocraft_doc::{Document, FxCommon, Gradient, Layer};
use photocraft_geom::{Rect, Size};

fn glow(paint: FxPaint) -> Glow {
    Glow {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        paint,
        technique: GlowTechnique::Softer,
        spread: 0.0,
        size: 10.0,
        contour: Contour::Linear,
        anti_alias: false,
        range: 0.5,
        jitter: 0.0,
        noise: 0.0,
        source: GlowSource::Edge,
        interpolation: None,
    }
}

fn black_to_white() -> FxPaint {
    FxPaint::Gradient(Gradient::default())
}

fn black_to_red_fading() -> FxPaint {
    FxPaint::Gradient(Gradient {
        stops: vec![(0.0, Color::BLACK), (1.0, Color::rgb(1.0, 0.0, 0.0))],
        opacity_stops: vec![(0.0, 1.0), (1.0, 0.0)],
        ..Gradient::default()
    })
}

fn render(glow: Glow) -> crate::Buffer {
    let mut doc = Document::with_background("Inner glow gradient", Size::new(400, 300), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut layer = Layer::raster("Shape", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(Rect::new(100, 75, 300, 225), &[1.0, 128.0 / 255.0, 0.0, 1.0]);
    layer.effects.items.push(Effect::InnerGlow(glow));
    doc.layers.push(layer);
    crate::flatten(&doc)
}

fn level(image: &crate::Buffer, x: i32, y: i32, channel: usize) -> i32 {
    (image.get(x, y)[channel] * 255.0).round() as i32
}

#[test]
fn the_gradient_colours_the_whole_layer_from_the_left_stop_to_the_right_stop() {
    let image = render(glow(black_to_white()));
    // The measured Source Edge profile is 2, 38, 83, ... 255 from the edge inwards: darkest at
    // the edge, rising to the right stop, which the interior keeps (the layer's orange is gone).
    let profile: Vec<i32> = (0..10).map(|i| level(&image, 200, 75 + i, 0)).collect();
    assert!(profile[0] < 40, "the edge takes the left stop: {profile:?}");
    assert!(profile.windows(2).all(|w| w[0] < w[1]), "the gradient runs inwards: {profile:?}");
    for (x, y) in [(200, 150), (110, 150), (289, 150), (200, 214)] {
        assert_eq!([level(&image, x, y, 0), level(&image, x, y, 1), level(&image, x, y, 2)], [255; 3], "interior ({x}, {y}) is the right stop");
    }
    assert_eq!(level(&image, 200, 74, 0), 255, "the glow stays inside the layer");
}

#[test]
fn the_centre_source_runs_the_gradient_the_other_way() {
    let image = render(Glow { source: GlowSource::Center, ..glow(black_to_white()) });
    assert_eq!(level(&image, 200, 150, 0), 0, "the interior takes the left stop");
    assert!(level(&image, 200, 75, 0) > 200, "the edge takes the right stop");
}

#[test]
fn the_gradients_opacity_replaces_the_glows_alpha() {
    let image = render(glow(black_to_red_fading()));
    assert_eq!([level(&image, 200, 150, 0), level(&image, 200, 150, 1), level(&image, 200, 150, 2)], [255, 128, 0], "a transparent end shows the layer");
    let edge = [level(&image, 200, 75, 0), level(&image, 200, 75, 1)];
    assert!(edge[0] < 60 && edge[1] < 30, "the opaque end covers the layer: {edge:?}");
    let reds: Vec<i32> = (0..10).map(|i| level(&image, 200, 75 + i, 0)).collect();
    assert!(reds.windows(2).all(|w| w[0] <= w[1]), "the layer shows through more and more: {reds:?}");
}

#[test]
fn a_solid_inner_glow_still_fades_into_the_layer() {
    let image = render(glow(FxPaint::Color(Color::BLACK)));
    assert_eq!(level(&image, 200, 150, 1), 128);
    assert!(level(&image, 200, 75, 1) < 30);
}

#[test]
fn an_outer_gradient_glow_still_fades_out_to_the_background() {
    let image = render(glow(black_to_white()));
    assert_eq!(level(&image, 200, 74, 0), 255, "an inner glow paints nothing outside");
    let mut doc = Document::with_background("Outer glow gradient", Size::new(400, 300), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut layer = Layer::raster("Shape", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(Rect::new(100, 75, 300, 225), &[1.0, 128.0 / 255.0, 0.0, 1.0]);
    layer.effects.items.push(Effect::OuterGlow(glow(black_to_white())));
    doc.layers.push(layer);
    let outer = crate::flatten(&doc);
    assert_eq!(level(&outer, 200, 150, 1), 128, "the layer is unchanged");
    let profile: Vec<i32> = (0..11).map(|i| level(&outer, 200, 74 - i, 0)).collect();
    assert!(profile[0] < 40, "the left stop sits at the layer's edge: {profile:?}");
    assert!(profile.windows(2).all(|w| w[0] <= w[1]), "the glow fades outwards: {profile:?}");
    assert_eq!(profile[10], 255, "nothing past the Size: {profile:?}");
}
