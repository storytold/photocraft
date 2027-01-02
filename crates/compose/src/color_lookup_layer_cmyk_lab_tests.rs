//! #25617: a Color Lookup layer's 3D LUT is an RGB table. In 8-bit CMYK and Lab documents the layer
//! keeps it but leaves the composite unchanged; RGB documents, and the 16-bit and 32-bit depths nobody measured, apply it as before.

use std::sync::Arc;

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::Adjustment;
use photocraft_geom::Rect;

use crate::Buffer;
use crate::adjust::{Transfer, apply_in, color_lookup_unapplied};

/// A 2-point LUT that inverts every channel.
fn inverting() -> Adjustment {
    let n = 2usize;
    let table: Vec<f32> = (0..n * n * n).flat_map(|i| [1.0 - (i % n) as f32, 1.0 - ((i / n) % n) as f32, 1.0 - (i / (n * n)) as f32]).collect();
    Adjustment::ColorLookup { name: "Inverted".into(), lut: Some(Arc::new(table)), size: 2, tetrahedral: false, dither: false, source: None }
}

const BEFORE: [f32; 4] = [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0, 1.0];

fn run(mode: ColorMode, depth: SampleType) -> [f32; 4] {
    let mut buf = Buffer { rect: Rect { x0: 0, y0: 0, x1: 1, y1: 1 }, px: vec![BEFORE] };
    apply_in(&inverting(), &mut buf, Transfer::Srgb, Some(depth), mode);
    buf.px[0]
}

#[test]
fn cmyk_and_lab_leave_the_pixels_unchanged_at_8_bit() {
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        assert_eq!(run(mode, SampleType::U8), BEFORE, "{mode:?}");
        assert!(color_lookup_unapplied(&inverting(), Some(SampleType::U8), mode), "{mode:?}");
    }
}

#[test]
fn rgb_still_applies_the_lut_on_every_channel() {
    let after = run(ColorMode::Rgb, SampleType::U8);
    for c in 0..3 {
        assert!((after[c] - (1.0 - BEFORE[c])).abs() < 0.01, "channel {c}: {after:?}");
    }
    assert_eq!(after[3], BEFORE[3], "alpha is untouched");
    assert!(!color_lookup_unapplied(&inverting(), Some(SampleType::U8), ColorMode::Rgb));
}

/// 16-bit and 32-bit CMYK and Lab documents are not measured: they keep applying the LUT as they did (#25617).
#[test]
fn cmyk_and_lab_keep_applying_the_lut_at_the_depths_not_measured() {
    for depth in [SampleType::U16, SampleType::F32] {
        let rgb = run(ColorMode::Rgb, depth);
        assert_ne!(rgb, BEFORE, "{depth:?}: the LUT changes the pixel");
        for mode in [ColorMode::Cmyk, ColorMode::Lab] {
            assert_eq!(run(mode, depth), rgb, "{mode:?} {depth:?}");
            assert!(!color_lookup_unapplied(&inverting(), Some(depth), mode), "{mode:?} {depth:?}");
        }
    }
}

/// #36298: an unapplied Color Lookup layer in an 8-bit CMYK or Lab document must stay on the native
/// compositor so flattening keeps the exact stored values of the hidden-layer document.
#[test]
fn cmyk_and_lab_8bit_flatten_with_color_lookup_stays_native_and_matches_hidden() {
    use photocraft_color::PixelFormat;
    use photocraft_doc::{Document, Layer, LayerContent};
    use photocraft_geom::Size;

    for (mode, fmt, px) in [
        (ColorMode::Cmyk, PixelFormat::CMYKA8, [0.25, 0.55, 0.15, 0.35, 1.0].as_slice()),
        (ColorMode::Lab, PixelFormat::new(ColorMode::Lab, SampleType::U8, true), [0.6, 0.85, 0.15, 1.0].as_slice()),
    ] {
        let mut doc = Document::new("doc", Size::new(4, 4), mode, SampleType::U8);
        let mut bg = Layer::raster("Background", fmt);
        bg.surface_mut().unwrap().fill_rect(doc.bounds(), px);
        doc.layers.push(bg);
        let hidden = crate::flatten_to_surface(&doc, fmt, None);

        let lookup = Layer { content: LayerContent::Adjustment(inverting()), ..Layer::raster("Lookup", fmt) };
        doc.layers.push(lookup);
        if mode == ColorMode::Cmyk {
            assert!(crate::native::InkStack::new(&doc).is_some(), "CMYK InkStack must keep an inactive 8-bit Color Lookup layer native");
            assert!(crate::cmyk::supports(&doc), "cmyk::supports must accept an inactive 8-bit Color Lookup layer");
        } else {
            assert!(crate::native_lab::LabStack::new(&doc).is_some(), "Lab LabStack must keep an inactive 8-bit Color Lookup layer native");
        }
        let shown = crate::flatten_to_surface(&doc, fmt, None);
        assert_eq!(
            shown.read_region(doc.bounds()),
            hidden.read_region(doc.bounds()),
            "{mode:?}: flattening with inactive Color Lookup must match hidden layer"
        );
    }
}

/// #36298: in a stack the native ink compositor can't take (a Multiply layer), an inactive Color Lookup
/// layer must not round the stored inks either: the composite equals the one with the layer hidden.
#[test]
fn cmyk_8bit_blended_stack_with_color_lookup_matches_hidden() {
    use photocraft_color::PixelFormat;
    use photocraft_color::blend::BlendMode;
    use photocraft_doc::{Document, Layer, LayerContent};
    use photocraft_geom::Size;

    let fmt = PixelFormat::CMYKA8;
    let mut doc = Document::new("doc", Size::new(4, 4), ColorMode::Cmyk, SampleType::U8);
    let layer = |name: &str, px: [f32; 5], blend: BlendMode, opacity: f32| {
        let mut l = Layer::raster(name, fmt);
        l.surface_mut().unwrap().fill_rect(doc.bounds(), &px);
        l.blend = blend;
        l.opacity = opacity;
        l
    };
    let bottom = layer("Bottom", [0.0, 0.0, 0.0, 0.0, 1.0], BlendMode::Normal, 1.0);
    let multiply = layer("Multiply", [3.0 / 255.0, 0.0, 0.0, 0.0, 1.0], BlendMode::Multiply, 0.55);
    let top = layer("Top", [0.0, 0.0, 0.0, 0.0, 1.0], BlendMode::Normal, 0.7);
    doc.layers.extend([bottom, multiply]);
    let mut lookup = Layer { content: LayerContent::Adjustment(inverting()), ..Layer::raster("Lookup", fmt) };
    lookup.visible = false;
    doc.layers.push(lookup);
    doc.layers.push(top);
    assert!(crate::cmyk::supports(&doc));
    let hidden = crate::cmyk::render_cmyk(&doc, doc.bounds()).unwrap();

    doc.layers[2].visible = true;
    assert!(crate::cmyk::supports(&doc));
    let shown = crate::cmyk::render_cmyk(&doc, doc.bounds()).unwrap();
    assert_eq!(shown.px, hidden.px, "an inactive Color Lookup layer must not change the stored inks");
}
