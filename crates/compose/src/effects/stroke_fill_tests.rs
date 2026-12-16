//! #16766: a stroke's own fill settings reach the render. A gradient stroke's Dither breaks its ramp into the
//! depth's levels as Gradient Overlay's does (#14901); a pattern stroke's Link with Layer and phase place its
//! tiles as Pattern Overlay's do.

use photocraft_color::{BlendMode, Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Effect, FxCommon, FxPaint, Gradient, GradientStyle, Layer, Pattern, StrokeFill, StrokeFx, StrokePosition};
use photocraft_geom::{Rect, Size};

/// A 6 x 5 tile of three colours, so any shift of the tiling shows.
fn tile() -> Pattern {
    let mut s = photocraft_raster::Surface::new(PixelFormat::RGBA8);
    s.fill_rect(Rect::new(0, 0, 6, 5), &[0.9, 0.2, 0.1, 1.0]);
    s.fill_rect(Rect::new(0, 0, 3, 3), &[0.1, 0.3, 0.9, 1.0]);
    s.fill_rect(Rect::new(3, 3, 6, 5), &[0.2, 0.8, 0.3, 1.0]);
    Pattern::new("tile", s, 6, 5)
}

/// A 96 x 80 white 8-bit document with an orange rectangle at x 23..63, y 17..53 (off the tile's grid) carrying a
/// 12 px outside stroke of `paint` with the fill settings `fill`.
fn fixture(paint: FxPaint, fill: StrokeFill, pattern: Option<Pattern>) -> Document {
    fixture_at(paint, fill, pattern, StrokePosition::Outside)
}

/// [`fixture`] with the stroke at `position`.
fn fixture_at(paint: FxPaint, fill: StrokeFill, pattern: Option<Pattern>, position: StrokePosition) -> Document {
    let mut doc = Document::with_background("Stroke fill", Size::new(96, 80), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    doc.patterns.extend(pattern);
    let mut layer = Layer::raster("Orange", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(Rect::from_xywh(23, 17, 40, 36), &[1.0, 0.5, 0.0, 1.0]);
    layer.effects.items.push(Effect::Stroke(StrokeFx { common: FxCommon::new(BlendMode::Normal, 1.0), size: 12.0, position, paint, overprint: false, fill }));
    doc.layers.push(layer);
    doc
}

/// The red channel of every pixel of the stroke's band above the rectangle (x 23..63, y 6..16), on 8-bit levels.
fn band(doc: &Document) -> Vec<i32> {
    let buf = crate::render(doc, doc.bounds());
    (6..16).flat_map(|y| (23..63).map(move |x| (x, y))).map(|(x, y)| (buf.get(x, y)[0] * 255.0).round() as i32).collect()
}

fn pattern_stroke(link: bool, phase: (f32, f32)) -> Document {
    let pat = tile();
    let paint = FxPaint::Pattern { name: pat.name.clone(), id: pat.id.clone(), scale: 1.0 };
    fixture(paint, StrokeFill { link, phase, ..StrokeFill::default() }, Some(pat))
}

/// Link with Layer off tiles the pattern from the canvas origin instead of the layer, and the phase moves the tiles:
/// each changes the stroke's pixels.
#[test]
fn pattern_stroke_follows_link_with_layer_and_phase() {
    let linked = band(&pattern_stroke(true, (0.0, 0.0)));
    assert!(linked.iter().any(|&r| r != 255), "the pattern stroke paints its band: {linked:?}");
    let unlinked = band(&pattern_stroke(false, (0.0, 0.0)));
    assert_ne!(unlinked, linked, "Link with Layer off moves the tiles to the canvas origin");
    let shifted = band(&pattern_stroke(false, (2.0, 1.0)));
    assert_ne!(shifted, unlinked, "the phase moves the tiles");
}

fn gradient_stroke(style: GradientStyle, dither: bool) -> Document {
    gradient_stroke_at(style, dither, StrokePosition::Outside)
}

fn gradient_stroke_at(style: GradientStyle, dither: bool, position: StrokePosition) -> Document {
    let gradient = Gradient { stops: vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], angle: 0.0, style, ..Gradient::default() };
    fixture_at(FxPaint::Gradient(gradient), StrokeFill { dither, ..StrokeFill::default() }, None, position)
}

/// The pixels `dither` on changed against off, outside and inside the rectangle, each by at most one level. A changed
/// pixel must lie in the stroke's band: within `out` px outside the rectangle or `inset` px inside its edge (0: the
/// stroke has no inside part), with one more pixel for anti-aliasing.
fn dithered_pixels(plain: &Document, dithered: &Document, out: i32, inset: i32) -> (usize, usize) {
    let plain = crate::render(plain, Rect::from_xywh(0, 0, 96, 80));
    let dithered = crate::render(dithered, Rect::from_xywh(0, 0, 96, 80));
    let level = |v: f32| (v * 255.0).round() as i32;
    let (mut outside, mut inside) = (0, 0);
    for y in 0..80 {
        for x in 0..96 {
            let (p, d) = (plain.get(x, y), dithered.get(x, y));
            for c in 0..3 {
                assert!((level(p[c]) - level(d[c])).abs() <= 1, "({x}, {y}) channel {c}: {} against {}", level(d[c]), level(p[c]));
            }
            if p != d {
                if (23..63).contains(&x) && (17..53).contains(&y) {
                    let depth = (x - 22).min(63 - x).min(y - 16).min(53 - y);
                    assert!(inset > 0 && depth <= inset + 1, "({x}, {y}) is {depth} px into the layer, under no stroke");
                    inside += 1;
                } else {
                    let (dx, dy) = ((23 - x).max(x - 62).max(0), (17 - y).max(y - 52).max(0));
                    let reach = out + 1;
                    assert!(dx * dx + dy * dy <= reach * reach, "({x}, {y}) is beyond the stroke's {out} px band");
                    outside += 1;
                }
            }
        }
    }
    (outside, inside)
}

/// Dither changes the gradient stroke's pixels by at most one level, and only inside the stroke.
#[test]
fn gradient_stroke_dither_moves_pixels_by_at_most_one_level() {
    let (outside, _) = dithered_pixels(&gradient_stroke(GradientStyle::Linear, false), &gradient_stroke(GradientStyle::Linear, true), 12, 0);
    assert!(outside > 0, "Dither changes the stroke's pixels");
}

/// A Shape Burst stroke is dithered too, on its outside part and, for a Center stroke, on its inside part.
#[test]
fn shape_burst_stroke_dither_moves_pixels_by_at_most_one_level() {
    let burst = |dither| gradient_stroke(GradientStyle::ShapeBurst, dither);
    let (outside, _) = dithered_pixels(&burst(false), &burst(true), 12, 0);
    assert!(outside > 0, "Dither changes an outside Shape Burst stroke's pixels");
    let center = |dither| gradient_stroke_at(GradientStyle::ShapeBurst, dither, StrokePosition::Center);
    let (outside, inside) = dithered_pixels(&center(false), &center(true), 6, 6);
    assert!(outside > 0 && inside > 0, "Dither changes both parts of a Center Shape Burst stroke: {outside} outside, {inside} inside");
}
