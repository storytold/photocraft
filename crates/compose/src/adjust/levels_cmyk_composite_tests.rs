//! #25721: a Levels layer's composite record in a CMYK document. The reference application's
//! readings in the issue are those of a Coated FOGRA39 document: 50 % gray reads (128,129,129),
//! composite input 64..255 gives (90,96,97) and a second layer with the Cyan row at 64..255
//! gives (35,87,95). The gray's inks are the reference application's own separation of sRGB 128
//! to that profile, measured for #14267: 49.0, 38.4, 38.4, 20.0 %.

use super::*;
use craft_cms::Builtin;
use photocraft_color::SampleType;
use photocraft_doc::{Document, Layer, LayerContent, Size};
use photocraft_geom::Rect;

/// The measured separation of sRGB 128, as ink amounts.
const GRAY_INK: [f32; 4] = [0.490, 0.384, 0.384, 0.200];

/// Input black 64 of 255, the rest of the row untouched.
fn from_64() -> LevelsChannel {
    LevelsChannel { in_black: 64.0 / 255.0, ..LevelsChannel::default() }
}

fn levels(master: LevelsChannel, cyan: LevelsChannel) -> Layer {
    let adj = Adjustment::Levels {
        master,
        per_channel: [cyan, LevelsChannel::default(), LevelsChannel::default()],
        space: ToneSpace::Cmyk,
        black: LevelsChannel::default(),
    };
    Layer::new("Levels", LayerContent::Adjustment(adj))
}

/// The gray fill as an 8-bit Coated FOGRA39 document.
fn gray_document() -> Document {
    let mut d = Document::new("gray", Size::new(4, 4), ColorMode::Cmyk, SampleType::U8);
    d.icc_profile = Some(Builtin::CoatedFogra39.profile().to_bytes());
    let mut fill = Layer::raster("fill", d.pixel_format());
    if let Some(s) = fill.surface_mut() {
        s.fill_rect(Rect::new(0, 0, 4, 4), &[GRAY_INK[0], GRAY_INK[1], GRAY_INK[2], GRAY_INK[3], 1.0]);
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
fn the_composite_row_and_a_stacked_cyan_row_give_the_measured_colours() {
    let mut d = gray_document();
    assert_reads(&d, [128.0, 129.0, 129.0]);
    d.layers.push(levels(from_64(), LevelsChannel::default()));
    assert_reads(&d, [90.0, 96.0, 97.0]);
    d.layers.push(levels(LevelsChannel::default(), from_64()));
    assert_reads(&d, [35.0, 87.0, 95.0]);
}
