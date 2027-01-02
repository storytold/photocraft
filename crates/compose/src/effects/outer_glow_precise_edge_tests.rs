//! #15006 - Outer Glow: a flat-contour Precise band's outermost pixel is soft on a pixel-aligned
//! edge.
//!
//! Measured on the issue's document: 60 x 60 px, transparent, a black 20 x 20 square at x/y
//! 20..39. Outer Glow Normal 100 %, Precise, Spread 0, Size 4 px, Range 50 %, custom flat contour
//! (0,255)-(255,255), Anti-aliased off. Along row 30, x 14 and 15 read alpha 0, x 16 (4 px out)
//! 213 and x 17..19 255. On the diagonal, (16, 16) reads 0, (17, 17) 161 and (18, 18) 255.

use super::{Contour, Effect, FxPaint, Glow, GlowSource, GlowTechnique};
use photocraft_color::{BlendMode, Color, ColorMode, SampleType};
use photocraft_doc::{Document, FxCommon, Layer, adjust::CurvePoint};
use photocraft_geom::{Rect, Size};

fn outer_glow(contour: Contour) -> Glow {
    Glow {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        paint: FxPaint::Color(Color::BLACK),
        technique: GlowTechnique::Precise,
        spread: 0.0,
        size: 4.0,
        contour,
        anti_alias: false,
        range: 0.5,
        jitter: 0.0,
        noise: 0.0,
        source: GlowSource::Edge,
        interpolation: None,
    }
}

fn flat() -> Contour {
    Contour::Custom { name: "Flat".into(), points: vec![CurvePoint { input: 0.0, output: 1.0 }, CurvePoint { input: 1.0, output: 1.0 }], corners: vec![] }
}

fn alphas(glow: Glow) -> impl Fn(i32, i32) -> u8 {
    let mut doc = Document::new("Outer glow", Size::new(60, 60), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Square", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(Rect::new(20, 20, 40, 40), &[0.0, 0.0, 0.0, 1.0]);
    layer.effects.items.push(Effect::OuterGlow(glow));
    doc.layers.push(layer);
    let image = crate::flatten(&doc);
    move |x, y| (image.get(x, y)[3] * 255.0).round() as u8
}

#[test]
fn the_pixel_at_size_px_out_is_soft() {
    let alpha = alphas(outer_glow(flat()));
    for (x, expected) in [(14, 0), (15, 0), (17, 255), (18, 255), (19, 255)] {
        assert_eq!(alpha(x, 30), expected, "x {x}");
    }
    let edge = alpha(16, 30);
    assert!(edge.abs_diff(213) <= 3, "x 16, 4 px out: expected 213, got {edge}");
}

/// #24009: Precise's solid part rounds to whole pixels (Size 16, Spread 40 %: 6 px, not 6.4), so
/// the falloff past it is Photoshop's, not brighter.
#[test]
fn precise_spread_rounds_to_whole_pixels() {
    let mut glow = outer_glow(Contour::Linear);
    glow.size = 16.0;
    glow.spread = 0.4;
    let alpha = alphas(glow);
    // The square's left edge is at x 20; pixels x 19..4 are 1..16 px out along row 30. Solid
    // through 6 px out (the rounded spread), then ½·(1 − (d − 6) / 11) at the pixel centres,
    // doubled by the 50 % Range: 7 px out reads 232, not the unrounded solid's 241.
    for (out, expected) in [(6, 255), (7, 232), (10, 162), (16, 23)] {
        let got = alpha(20 - out, 30);
        assert!(got.abs_diff(expected) <= 2, "{out} px out: expected {expected}, got {got}");
    }
}

/// #26288, item 1: the linear ramp continues through the rounded spread at higher Ranges.
#[test]
fn precise_outer_glow_spread_uses_the_range_scaled_ramp() {
    for (size, spread) in [(16.0_f32, 0.4_f32), (8.0, 0.75)] {
        let solid = (size * spread).round();
        let soft = size + 1.0 - solid;
        for range in [0.25, 0.5, 0.75, 1.0] {
            let glow = Glow { size, spread, range, ..outer_glow(Contour::Linear) };
            let alpha = alphas(glow);
            for out in 1..=size as i32 + 1 {
                // The reported distance is centre-to-centre, so one pixel beyond the edge
                // has D = 1. The transfer stretches the same ramp by Range even within r.
                let expected = ((0.5 * (1.0 - (out as f32 - solid) / soft) / range).clamp(0.0, 1.0) * 255.0).round() as u8;
                let got = alpha(20 - out, 30);
                assert!(got.abs_diff(expected) <= 2, "Size {size}, Spread {spread}, Range {range}, {out} px out: expected {expected}, got {got}");
            }
        }
    }
}

#[test]
fn the_corner_diagonal_fades_the_same_way() {
    let alpha = alphas(outer_glow(flat()));
    assert_eq!(alpha(16, 16), 0);
    assert_eq!(alpha(18, 18), 255);
    let diagonal = alpha(17, 17);
    assert!(diagonal.abs_diff(161) <= 5, "(17, 17), √18 px out: expected 161, got {diagonal}");
}
