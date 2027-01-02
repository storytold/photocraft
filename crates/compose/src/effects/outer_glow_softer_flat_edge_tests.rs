//! #15001 - Outer Glow: a flat-contour Softer glow above Size 10 fades over its outer pixels as
//! the reference application's does (Sizes 2 to 10: `outer_glow_softer_edge_tests`).
//!
//! Measured on the reference application: Outer Glow Normal 100 %, Softer, Spread 0, Range 50 %,
//! custom flat contour (0,255)-(255,255), Anti-aliased off, rows read outwards from a square's
//! straight edge (255 = full glow), `d` px out from the edge pixel, from the outermost lit pixel
//! inwards, with nothing at Size px out:
//!
//! - Size 20, d = 19..10: `5, 15, 30, 50, 75, 105, 139, 179, 224, 255`.
//! - Size 30, d = 29..15: `2, 7, 14, 23, 34, 48, 64, 83, 103, 126, 152, 179, 209, 241, 255`.
//!
//! The document here is black on transparent, so the flattened alpha outside the shape is the
//! glow's coverage, the same level the measured red channel reads on black.

use super::{Contour, Effect, FxPaint, Glow, GlowSource, GlowTechnique};
use photocraft_color::{BlendMode, Color, ColorMode, SampleType};
use photocraft_doc::{Document, FxCommon, Layer, adjust::CurvePoint};
use photocraft_geom::{Rect, Size};

/// The document's side: room for a Size 30 glow on every side of the square.
const DOC: i32 = 140;
/// The square spans `SQ0..SQ1` on both axes: 70 px, taller than a Size 30 tent (61 rows), so the
/// middle row reads a straight edge.
const SQ0: i32 = 35;
const SQ1: i32 = 105;
/// The middle row, where the square's left edge is straight for every Size here.
const ROW: i32 = 70;

fn flat() -> Contour {
    Contour::Custom { name: "Flat".into(), points: vec![CurvePoint { input: 0.0, output: 1.0 }, CurvePoint { input: 1.0, output: 1.0 }], corners: vec![] }
}

fn outer_glow(size: f32) -> Glow {
    Glow {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        paint: FxPaint::Color(Color::BLACK),
        technique: GlowTechnique::Softer,
        spread: 0.0,
        size,
        contour: flat(),
        anti_alias: false,
        range: 0.5,
        jitter: 0.0,
        noise: 0.0,
        source: GlowSource::Edge,
        interpolation: None,
    }
}

/// The flattened 8-bit alpha of a black layer filled over `fill` with `glow`.
fn alphas(fill: Rect, glow: Glow) -> impl Fn(i32, i32) -> u8 {
    let mut doc = Document::new("Outer glow", Size::new(DOC as u32, DOC as u32), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Shape", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(fill, &[0.0, 0.0, 0.0, 1.0]);
    layer.effects.items.push(Effect::OuterGlow(glow));
    doc.layers.push(layer);
    let image = crate::flatten(&doc);
    move |x, y| (image.get(x, y)[3] * 255.0).round() as u8
}

/// The square's row `ROW`, `d` px out from its left edge pixel (d = 1 is the first pixel outside).
fn square_row(size: f32) -> impl Fn(i32) -> u8 {
    let alpha = alphas(Rect::new(SQ0, SQ0, SQ1, SQ1), outer_glow(size));
    move |d| alpha(SQ0 - d, ROW)
}

/// Checks `want`, listed from `d = first` inwards, within `tol` levels, and that nothing paints
/// from `first + 1` out to `first + 3`.
fn assert_row(size: f32, first: i32, want: &[u8], tol: u8) {
    let row = square_row(size);
    for d in first + 1..=first + 3 {
        assert_eq!(row(d), 0, "size {size}: {d} px out is beyond the measured glow");
    }
    for (d, &want) in (1..=first).rev().zip(want) {
        let got = row(d);
        assert!(got.abs_diff(want) <= tol, "size {size}, {d} px out: expected {want}, got {got} (row {want:?} from {first} px out)");
    }
}

/// Size 20 and 30 match the measured rows within 2 levels, and paint nothing from Size px out.
/// With the fixed knee of Sizes 2 to 10, Size 20's soft pixels painted up to about 15 levels high.
#[test]
fn sizes_20_and_30_fade_as_measured() {
    assert_row(20.0, 19, &[5, 15, 30, 50, 75, 105, 139, 179, 224, 255], 2);
    assert_row(30.0, 29, &[2, 7, 14, 23, 34, 48, 64, 83, 103, 126, 152, 179, 209, 241, 255], 2);
}

/// The measured fade belongs to the flat contour alone. A contour that starts high but falls
/// steeply (Cone - Inverted's shape) keeps its own bright outer band, which the fade would cut:
/// the pixel next to the reach's last one paints far above the flat contour's there.
#[test]
fn steep_high_start_contour_keeps_its_outer_band() {
    let cone_inverted = Contour::Custom {
        name: "Cone - Inverted".into(),
        points: vec![CurvePoint { input: 0.0, output: 1.0 }, CurvePoint { input: 0.5, output: 0.0 }, CurvePoint { input: 1.0, output: 0.0 }],
        corners: vec![false, false, false],
    };
    for size in [10.0, 20.0] {
        let flat_row = square_row(size);
        let alpha = alphas(Rect::new(SQ0, SQ0, SQ1, SQ1), Glow { contour: cone_inverted.clone(), ..outer_glow(size) });
        let d = size as i32 - 1;
        let (steep, flat) = (alpha(SQ0 - d, ROW), flat_row(d));
        assert!(steep > flat + 100, "size {size}, {d} px out: steep contour {steep} should stay well above the flat contour's {flat}");
    }
}

/// A flat contour below 100 % takes the same fade (#15001): Size 10, Range 50 %, a flat 50 %
/// contour reads `21, 64, 127, 128, 128` from 9 px out inwards and nothing at 10 px out. Without
/// the fade the band is solid through the whole reach, 10 px out included.
#[test]
fn flat_half_contour_fades_as_measured() {
    let half =
        Contour::Custom { name: "Flat".into(), points: vec![CurvePoint { input: 0.0, output: 0.5 }, CurvePoint { input: 1.0, output: 0.5 }], corners: vec![] };
    let alpha = alphas(Rect::new(SQ0, SQ0, SQ1, SQ1), Glow { contour: half, ..outer_glow(10.0) });
    assert_eq!(alpha(SQ0 - 10, ROW), 0, "nothing paints at Size px out");
    for (d, want) in (5..=9).rev().zip([21u8, 64, 127, 128, 128]) {
        let got = alpha(SQ0 - d, ROW);
        assert!(got.abs_diff(want) <= 2, "{d} px out: expected {want}, got {got}");
    }
}
