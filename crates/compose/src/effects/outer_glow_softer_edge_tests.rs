//! #15006 - Outer Glow: a flat-contour Softer band fades over its outer pixels.
//!
//! The issue's document: 60 x 60 px, transparent, a black 20 x 20 square at x/y 20..39. Outer Glow
//! Normal 100 %, Softer, Spread 0, Range 50 %, custom flat contour (0,255)-(255,255),
//! Anti-aliased off. The reference application's flat-contour Softer rows on a straight edge, read
//! outwards from the shape (#11651, Range 50 %, Spread 0; #15001 for the empty pixel at Size 4):
//! Size 2 `255`, Size 4 `255, 255, 133`, Size 10 `255 x5, 213, 127, 64, 21`, then nothing, the
//! pixel at Size px out included.

use super::{Contour, Effect, FxPaint, Glow, GlowSource, GlowTechnique};
use photocraft_color::{BlendMode, Color, ColorMode, SampleType};
use photocraft_doc::{Document, FxCommon, Layer, adjust::CurvePoint};
use photocraft_geom::{Rect, Size};

fn softer_flat_glow(size: f32) -> Glow {
    Glow {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        paint: FxPaint::Color(Color::BLACK),
        technique: GlowTechnique::Softer,
        spread: 0.0,
        size,
        contour: Contour::Custom {
            name: "Flat".into(),
            points: vec![CurvePoint { input: 0.0, output: 1.0 }, CurvePoint { input: 1.0, output: 1.0 }],
            corners: vec![],
        },
        anti_alias: false,
        range: 0.5,
        jitter: 0.0,
        noise: 0.0,
        source: GlowSource::Edge,
        interpolation: None,
    }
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

/// Along row 30, the pixels `d` px out from the square's left (x 20 - d) and right (x 39 + d)
/// edges read the reference application's row within 3 levels, and the pixels at Size and Size + 1
/// px out read 0.
#[test]
fn softer_flat_contour_fades_like_the_reference_at_sizes_2_4_and_10() {
    let rows: [(f32, &[u8]); 3] = [(2.0, &[255]), (4.0, &[255, 255, 133]), (10.0, &[255, 255, 255, 255, 255, 213, 127, 64, 21])];
    for (size, row) in rows {
        let alpha = alphas(softer_flat_glow(size));
        for (i, &want) in row.iter().enumerate() {
            let d = i as i32 + 1;
            for (side, x) in [("left", 20 - d), ("right", 39 + d)] {
                let got = alpha(x, 30);
                assert!(got.abs_diff(want) <= 3, "size {size}, {side} edge, {d} px out: expected {want}, got {got}");
            }
        }
        let size_px = size as i32;
        for d in [size_px, size_px + 1] {
            for (side, x) in [("left", 20 - d), ("right", 39 + d)] {
                assert_eq!(alpha(x, 30), 0, "size {size}, {side} edge, {d} px out: beyond the reference's glow");
            }
        }
    }
}
