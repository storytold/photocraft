//! #30972, #31002, #30974: a portable float map holds linear light and no transparency, like Radiance HDR.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, Layer, Size};
use photocraft_geom::Rect;

use crate::{ExportOptions, export, import};

const SIZE: Size = Size { width: 8, height: 4 };

/// A 32-bit document filled with white, with these pixels in its second row.
fn document(mode: ColorMode, pixels: &[&[f32]]) -> Document {
    let mut doc = Document::with_background("map", SIZE, mode, SampleType::F32, Color::WHITE);
    let surface = doc.layers[0].surface_mut().unwrap();
    for (x, pixel) in pixels.iter().enumerate() {
        surface.write_pixel(x as i32, 1, &[*pixel, &[1.0]].concat());
    }
    doc
}

fn save(doc: &Document, name: &str) -> Vec<u8> {
    export(doc, name, &ExportOptions::default()).unwrap().bytes
}

/// The samples a float map with this `header` holds for the second row. The bottom row comes first.
fn row(bytes: &[u8], header: &str, channels: usize) -> Vec<f32> {
    let end = bytes.iter().enumerate().filter(|(_, b)| **b == b'\n').nth(2).unwrap().0 + 1;
    assert!(bytes.starts_with(header.as_bytes()), "{:?}", String::from_utf8_lossy(&bytes[..end]));
    let samples: Vec<f32> = bytes[end..].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    let len = SIZE.width as usize * channels;
    samples[2 * len..3 * len].to_vec()
}

/// The colour channels of the second row of the document's picture.
fn shown(doc: &Document, channels: usize) -> Vec<f32> {
    let surface = doc.layers[0].surface().unwrap();
    (0..SIZE.width as i32).flat_map(|x| surface.pixel(x, 1)[..channels].to_vec()).collect()
}

#[track_caller]
fn assert_near(got: &[f32], want: &[f32], within: f32) {
    assert!(got.len() >= want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < within), "{got:?}, not {want:?}");
}

/// Levels 128 and 200 of 255, a value above white and one below black, as measured in the reference application's file.
#[test]
fn a_float_map_is_written_with_linear_values() {
    let doc = document(ColorMode::Rgb, &[&[128.0 / 255.0; 3], &[200.0 / 255.0, 0.0, 1.0], &[1.805, 0.0, -0.621]]);
    let written = row(&save(&doc, "map.pfm"), "PF\n", 3);
    assert_near(&written, &[0.21585, 0.21585, 0.21585, 0.57756, 0.0, 1.0, 3.9, 0.0, -0.04807], 1e-3);
    // An untagged gray document is shown in the Dot Gain 20 %-compatible working gray: the light of
    // an OpenEXR file of the document with that profile, not of its samples read as sGray.
    let mut gray = document(ColorMode::Grayscale, &[&[0.2], &[0.5], &[0.8]]);
    let written = row(&save(&gray, "map.pfm"), "Pf\n", 1);
    gray.icc_profile = Some(std::sync::Arc::new(craft_cms::Builtin::DotGain20Compat.profile().to_bytes().to_vec()));
    let light = shown(&import("map.exr", &save(&gray, "map.exr")).unwrap().document, 1);
    assert_near(&written, &light, 1e-3);
    let srgb_reading = shown(&import("map.exr", &save(&document(ColorMode::Grayscale, &[&[0.2], &[0.5], &[0.8]]), "map.exr")).unwrap().document, 1);
    assert!((written[1] - srgb_reading[1]).abs() > 1e-3, "{written:?} is the sGray reading {srgb_reading:?}");
}

#[test]
fn an_opened_float_map_is_linear_and_saves_the_same_values() {
    let (rgb, gray): ([&[f32]; 2], [&[f32]; 2]) = ([&[0.1, 0.5, 0.9], &[2.0, 1.0, 0.0]], [&[0.3], &[1.5]]);
    for (mode, header, pixels) in [(ColorMode::Rgb, "PF\n", rgb), (ColorMode::Grayscale, "Pf\n", gray)] {
        let doc = document(mode, &pixels);
        let channels = pixels[0].len();
        let bytes = save(&doc, "map.pfm");
        let opened = import("map.pfm", &bytes).unwrap().document;
        assert_eq!((opened.mode, opened.depth), (mode, SampleType::F32));
        assert_eq!(shown(&opened, channels), row(&bytes, header, channels), "{mode:?}: the values are not changed");
        let exr = import("map.exr", &save(&doc, "map.exr")).unwrap().document;
        assert!(opened.icc_profile.is_some() && opened.icc_profile == exr.icc_profile, "{mode:?}: the linear profile of OpenEXR files");
        assert_near(&row(&save(&opened, "map.pfm"), header, channels), &row(&bytes, header, channels), 1e-5);
    }
}

#[test]
fn transparency_is_composited_on_white_as_for_radiance() {
    let mut doc = Document::new("map", SIZE, ColorMode::Rgb, SampleType::F32);
    let mut layer = Layer::raster("Layer 1", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 4, 4), &[30.0 / 255.0, 200.0 / 255.0, 30.0 / 255.0, 128.0 / 255.0]);
    doc.layers.push(layer);
    let saved = export(&doc, "map.pfm", &ExportOptions::default()).unwrap();
    let written = row(&saved.bytes, "PF\n", 3);
    let radiance = shown(&import("map.hdr", &save(&doc, "map.hdr")).unwrap().document, 3);
    assert_near(&written, &radiance, 0.01);
    assert_near(&written[12..], &[1.0; 12], 1e-5);
    assert!(saved.warnings.iter().any(|w| w.contains("over white")), "{:?}", saved.warnings);
}

/// A float map holds no profile, so the one a document has is lost, unless it is the profile the file is read with.
#[test]
fn a_profile_that_is_lost_is_reported() {
    let warned = |doc: &Document| export(doc, "map.pfm", &ExportOptions::default()).unwrap().warnings.iter().any(|w| w.contains("colour profile"));
    for mode in [ColorMode::Rgb, ColorMode::Grayscale] {
        let mut doc = document(mode, &[]);
        assert!(!warned(&doc), "{mode:?} without a profile");
        doc.icc_profile = crate::linear_light_profile(mode);
        assert!(doc.icc_profile.is_some() && !warned(&doc), "{mode:?} from a float map");
        let own = if mode == ColorMode::Rgb { craft_cms::Builtin::AdobeRgbCompat } else { craft_cms::Builtin::DotGain20Compat };
        doc.icc_profile = Some(std::sync::Arc::new(own.profile().to_bytes().to_vec()));
        assert!(warned(&doc), "{mode:?} with a profile of its own");
    }
}

/// Not measured, so as before: a gray map leaves the transparency out and keeps the gray of the pixels.
#[test]
fn a_gray_float_map_drops_the_transparency() {
    let mut doc = Document::new("map", SIZE, ColorMode::Grayscale, SampleType::F32);
    let mut layer = Layer::raster("Layer 1", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 8, 4), &[0.2, 0.5]);
    doc.layers.push(layer);
    let saved = export(&doc, "map.pfm", &ExportOptions::default()).unwrap();
    let opaque = document(ColorMode::Grayscale, &[&[0.2]]);
    assert_near(&row(&saved.bytes, "Pf\n", 1), &row(&save(&opaque, "map.pfm"), "Pf\n", 1)[..1], 1e-4);
    assert!(!saved.warnings.iter().any(|w| w.contains("over white")), "{:?}", saved.warnings);
}

/// Netpbm files with whole-number samples are read and written as before.
#[test]
fn other_portable_maps_stay_as_they_are() {
    let mut doc = Document::new("map", SIZE, ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Layer 1", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 4, 4), &[0.2, 0.6, 1.0, 0.6]);
    doc.layers.push(layer);
    let opened = import("map.pam", &save(&doc, "map.pam")).unwrap().document;
    assert_eq!(opened.icc_profile, None);
    let (now, before) = (opened.layers[0].surface().unwrap().pixel(1, 1), doc.layers[0].surface().unwrap().pixel(1, 1));
    assert_near(&now, &before, 1e-5);
}
