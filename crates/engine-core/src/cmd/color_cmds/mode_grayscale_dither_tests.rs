use super::*;

fn convert(depth: u32, dither: bool, color: &str) -> Vec<f32> {
    let mut s = crate::session();
    s.execute("edit.colorSettings", json!({"workingGray": "gray-gamma-2.2", "dither": dither})).unwrap();
    s.execute("file.new", json!({"width": 100, "height": 50, "depth": depth})).unwrap();
    crate::tests::fill_active(&mut s, None, color);
    s.execute("image.mode.grayscale", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    let surface = doc.layers[0].surface().unwrap();
    surface.read_region(doc.bounds()).chunks_exact(surface.channels()).map(|px| px[0]).collect()
}

#[test]
fn gray_conversion_dithers_red_without_disturbing_black_or_white() {
    let red = convert(8, true, "#ff0000");
    assert!(red.iter().all(|v| matches!((v * 255.0).round() as u8, 128 | 129)));
    let mean = red.iter().sum::<f32>() * 255.0 / red.len() as f32;
    assert!((mean - 128.76).abs() < 0.1, "{mean}");
    for (color, expected) in [("#000000", 0.0), ("#ffffff", 1.0)] {
        assert!(convert(8, true, color).iter().all(|v| *v == expected));
    }
}

#[test]
fn disabled_dither_and_deeper_documents_keep_flat_color() {
    let flat = convert(8, false, "#ff0000");
    assert!(flat.iter().all(|v| *v == flat[0]));
    for depth in [16, 32] {
        assert_eq!(convert(depth, true, "#ff0000"), convert(depth, false, "#ff0000"));
    }
}

#[test]
fn a_large_implicit_plane_uses_the_ordinary_conversion() {
    let mut doc = Document::new("large", photocraft_geom::Size::new(100_000, 100_000), ColorMode::Rgb, SampleType::U8);
    let mut layer = photocraft_doc::Layer::raster("plane", PixelFormat::RGBA8);
    *layer.surface_mut().unwrap() = Surface::with_default(PixelFormat::RGBA8, &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(layer);
    let mut ordinary = doc.clone();
    let source = Builtin::Srgb.profile();
    let target = Builtin::GrayGamma22.profile();
    convert_document_from(&mut ordinary, source, target, Intent::RelativeColorimetric, true).unwrap();
    profile_dither::grayscale(&mut doc, source, target, Intent::RelativeColorimetric, true).unwrap();
    assert_eq!(doc.layers[0].surface(), ordinary.layers[0].surface());
}
