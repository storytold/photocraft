//! Darker Color and Lighter Color layers compare whole-level luminosities in 8-bit RGB documents
//! only (#17533).
use photocraft_color::{BlendMode, ColorMode, SampleType};
use photocraft_compose::render;
use photocraft_doc::{Document, Layer};
use photocraft_geom::Size;

/// The red channel of a `top` Lighter Color layer over `base`, as rendered at 8-bit precision.
fn red(depth: SampleType, base: [u8; 3], top: [u8; 3]) -> u8 {
    let mut doc = Document::new("levels", Size::new(2, 2), ColorMode::Rgb, depth);
    for (name, c, blend) in [("base", base, BlendMode::Normal), ("top", top, BlendMode::LighterColor)] {
        let mut layer = Layer::raster(name, doc.pixel_format());
        let c = c.map(|v| f32::from(v) / 255.0);
        layer.surface_mut().unwrap().fill_rect(doc.bounds(), &[c[0], c[1], c[2], 1.0]);
        layer.blend = blend;
        doc.layers.push(layer);
    }
    (render(&doc, doc.bounds()).px[0][0] * 255.0).round() as u8
}

#[test]
fn only_eight_bit_documents_round_the_luminosities() {
    // The source's lum is a little above grey 128 but rounds to the same level.
    let (base, top) = ([128, 128, 128], [79, 140, 201]);
    assert_eq!(red(SampleType::U8, base, top), base[0]);
    assert_eq!(red(SampleType::U16, base, top), top[0]);
    assert_eq!(red(SampleType::F32, base, top), top[0]);
}
