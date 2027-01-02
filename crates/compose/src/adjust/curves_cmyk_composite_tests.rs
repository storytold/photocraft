//! #25629: a Curves layer's composite and ink records in a CMYK document. The reference
//! application's readings in the issue are those of a Coated FOGRA39 document: 50 % gray reads
//! (128,129,129), composite curve 0,0 128,200 255,255 gives (205,210,214) and a second layer
//! with the Cyan curve 0,0 128,200 255,255 gives (238,223,216). The gray's inks are the
//! reference application's own separation of sRGB 128 to that profile, measured for #14267:
//! 49.0, 38.4, 38.4, 20.0 %.

use super::*;
use craft_cms::Builtin;
use photocraft_color::SampleType;
use photocraft_doc::{Document, Layer, LayerContent, Size};
use photocraft_geom::Rect;

/// The measured separation of sRGB 128, as ink amounts.
const GRAY_INK: [f32; 4] = [0.490, 0.384, 0.384, 0.200];

fn pts(p: &[(u32, u32)]) -> Vec<CurvePoint> {
    p.iter().map(|&(i, o)| CurvePoint { input: i as f32 / 255.0, output: o as f32 / 255.0 }).collect()
}

fn lift_midtone() -> Vec<CurvePoint> {
    pts(&[(0, 0), (128, 200), (255, 255)])
}

fn straight() -> Vec<CurvePoint> {
    pts(&[(0, 0), (255, 255)])
}

fn curves(master: Vec<CurvePoint>, cyan: Vec<CurvePoint>) -> Layer {
    let adj = Adjustment::Curves {
        master,
        per_channel: [cyan, straight(), straight()],
        space: ToneSpace::Cmyk,
        black: Vec::new(),
        pencil: false,
        gray_pick_midpoints: None,
    };
    Layer::new("Curves", LayerContent::Adjustment(adj))
}

/// The gray fill as an 8-bit Coated FOGRA39 document.
fn gray_document() -> Document {
    let mut d = Document::new("gray", Size::new(16, 16), ColorMode::Cmyk, SampleType::U8);
    d.icc_profile = Some(Builtin::CoatedFogra39.profile().to_bytes());
    let mut fill = Layer::raster("fill", d.pixel_format());
    if let Some(s) = fill.surface_mut() {
        s.fill_rect(Rect::new(0, 0, 16, 16), &[GRAY_INK[0], GRAY_INK[1], GRAY_INK[2], GRAY_INK[3], 1.0]);
    }
    d.layers.push(fill);
    d
}

/// The document's composite at one pixel as an 8-bit read-out shows it: whole levels.
fn reading(d: &Document) -> [f32; 3] {
    let p = crate::flatten(d).px[5];
    [0, 1, 2].map(|c| (p[c] * 255.0).round())
}

#[track_caller]
fn assert_reads(d: &Document, measured: [f32; 3]) {
    let got = reading(d);
    assert!(got.iter().zip(measured).all(|(g, m)| (g - m).abs() <= 2.0), "{got:?}, measured {measured:?}");
}

#[test]
fn the_composite_curve_and_a_stacked_cyan_curve_give_the_measured_colours() {
    let mut d = gray_document();
    assert_reads(&d, [128.0, 129.0, 129.0]);
    d.layers.push(curves(lift_midtone(), straight()));
    assert_reads(&d, [205.0, 210.0, 214.0]);
    d.layers.push(curves(straight(), lift_midtone()));
    assert_reads(&d, [238.0, 223.0, 216.0]);
}
