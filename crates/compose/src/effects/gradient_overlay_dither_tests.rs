//! #14901 - MISSING-FEATURE-LAYER-STYLE-GRADIENT-OVERLAY-DITHER.
//!
//! The issue's test document: 400 x 300 RGB 8 bit, white Background, an orange (255, 128, 0)
//! layer rectangle at x 100..300, y 75..225 with a black-to-white Gradient Overlay, Normal
//! 100 %, Linear, angle 90, scale 100. The reference application's Dither turns the flat row
//! y 150, x 150..154 (`128 128 128 128 128`) into a pattern of one level up or down
//! (`127 128 127 128 127`).

use photocraft_color::{BlendMode, Color, ColorMode, SampleType};
use photocraft_doc::{Document, Effect, FxCommon, Gradient, Layer};
use photocraft_geom::{Rect, Size};

fn fixture(dither: bool) -> Document {
    let mut doc = Document::with_background("Dither", Size::new(400, 300), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut layer = Layer::raster("Orange", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(Rect::from_xywh(100, 75, 200, 150), &[1.0, 128.0 / 255.0, 0.0, 1.0]);
    let gradient = Gradient { stops: vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], angle: 90.0, ..Gradient::default() };
    layer.effects.items.push(Effect::GradientOverlay { common: FxCommon::new(BlendMode::Normal, 1.0), gradient, dither, interpolation: None });
    doc.layers.push(layer);
    doc
}

/// The red channel of row `y` at each of `xs`, on 8-bit levels.
fn row(doc: &Document, y: i32, xs: impl IntoIterator<Item = i32>) -> Vec<i32> {
    let buf = crate::render(doc, doc.bounds());
    xs.into_iter().map(|x| (buf.get(x, y)[0] * 255.0).round() as i32).collect()
}

/// Done when: with Dither on, row y 150 x 150..154 is not flat and stays within one level of the
/// undithered value; with it off the row is flat.
#[test]
fn dither_breaks_the_flat_row_by_at_most_one_level() {
    let plain = row(&fixture(false), 150, 150..155);
    assert!(plain.windows(2).all(|w| w[0] == w[1]), "Dither off: the row is flat, got {plain:?}");
    let dithered = row(&fixture(true), 150, 150..155);
    assert!(dithered.windows(2).any(|w| w[0] != w[1]), "Dither on: the row is not flat, got {dithered:?}");
    for (d, p) in dithered.iter().zip(&plain) {
        assert!((d - p).abs() <= 1, "Dither on: {dithered:?} strays more than one level from {plain:?}");
    }
}

/// The noise stays a fraction of a level everywhere in the overlay: down the column through the
/// layer no dithered pixel is more than one level from the undithered one, and outside the layer
/// nothing changes.
#[test]
fn dither_moves_no_pixel_by_more_than_one_level() {
    let plain = crate::render(&fixture(false), Rect::from_xywh(0, 0, 400, 300));
    let dithered = crate::render(&fixture(true), Rect::from_xywh(0, 0, 400, 300));
    let level = |v: f32| (v * 255.0).round() as i32;
    let mut changed = 0;
    for y in 60..240 {
        for x in [90, 150, 200, 299, 310] {
            let (p, d) = (plain.get(x, y), dithered.get(x, y));
            for c in 0..3 {
                assert!((level(p[c]) - level(d[c])).abs() <= 1, "({x}, {y}) channel {c}: {} against {}", level(d[c]), level(p[c]));
            }
            if !(100..300).contains(&x) || !(75..225).contains(&y) {
                assert_eq!(p, d, "({x}, {y}) lies outside the layer");
            } else if level(p[0]) != level(d[0]) {
                changed += 1;
            }
        }
    }
    assert!(changed > 0, "Dither on changes some pixels of the overlay");
}
