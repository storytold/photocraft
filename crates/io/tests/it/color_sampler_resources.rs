//! Color Sampler points in PSD, TIFF, JPEG and PCRAFT files (#11742).

use std::sync::Arc;

use craft_psd::ImageResource;
use craft_psd::color_samplers::{COLOR_SAMPLERS, COLOR_SAMPLERS_OLD, to_bytes, to_legacy_bytes};
use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_geom::Size;
use photocraft_io::{ExportOptions, XmpEmbed, export, import};

const POINTS: [[f64; 2]; 3] = [[90.5, 70.5], [0.5, 0.5], [119.75, 84.25]];

fn doc(mode: ColorMode) -> Document {
    let mut d = Document::with_background("samplers", Size::new(120, 90), mode, SampleType::U8, Color::WHITE);
    d.color_samplers = POINTS.to_vec();
    d
}

fn reopened(d: &Document, ext: &str, opts: &ExportOptions) -> Vec<[f64; 2]> {
    let name = format!("s.{ext}");
    import(&name, &export(d, &name, opts).unwrap().bytes).unwrap().document.color_samplers
}

#[test]
fn points_come_back_from_every_format_that_keeps_them() {
    let all = ExportOptions::default();
    let mut layered = doc(ColorMode::Rgb);
    layered.layers.push(Layer::raster("Layer 1", PixelFormat::RGBA8));
    for ext in ["psd", "psb", "tif", "jpg", "pcraft"] {
        assert_eq!(reopened(&doc(ColorMode::Rgb), ext, &all), POINTS, "{ext}");
        assert_eq!(reopened(&layered, ext, &all), POINTS, "{ext}, layered");
    }
    let layered_tiff = ExportOptions { tiff_layers: true, ..Default::default() };
    assert_eq!(reopened(&layered, "tif", &layered_tiff), POINTS, "layered TIFF");
    assert!(reopened(&doc(ColorMode::Rgb), "png", &all).is_empty());
    for xmp in [XmpEmbed::None, XmpEmbed::Contact] {
        let opts = ExportOptions { xmp, ..layered_tiff.clone() };
        assert!(reopened(&doc(ColorMode::Rgb), "jpg", &opts).is_empty(), "JPEG, {xmp:?}");
        assert!(reopened(&doc(ColorMode::Rgb), "tif", &opts).is_empty(), "flat TIFF, {xmp:?}");
        assert!(reopened(&layered, "tif", &opts).is_empty(), "layered TIFF, {xmp:?}");
    }
}

/// A `.pcraft` file from a version that kept the records of a PSD without reading them.
#[test]
fn an_older_pcraft_gets_its_points_from_the_kept_records() {
    let mut old = doc(ColorMode::Rgb);
    old.color_samplers.clear();
    old.metadata.psd_resources.push((COLOR_SAMPLERS_OLD, String::new(), Arc::new(to_legacy_bytes(&POINTS[..1]))));
    old.metadata.psd_resources.push((COLOR_SAMPLERS, String::new(), Arc::new(to_bytes(&POINTS))));
    let bytes = export(&old, "s.pcraft", &ExportOptions::default()).unwrap().bytes;
    let mut d = import("s.pcraft", &bytes).unwrap().document;
    assert_eq!(d.color_samplers, POINTS);
    d.color_samplers.clear();
    assert!(reopened(&d, "psd", &ExportOptions::default()).is_empty(), "cleared points stay cleared");
}

/// An older `.pcraft` whose kept records cannot be read opens without points, warns, and keeps them.
#[test]
fn an_older_pcraft_with_unreadable_records_warns() {
    let bad = vec![0, 0, 0, 3, 255, 255, 255, 255, 1];
    let mut old = doc(ColorMode::Rgb);
    old.color_samplers.clear();
    old.metadata.psd_resources.push((COLOR_SAMPLERS, String::new(), Arc::new(bad.clone())));
    let bytes = export(&old, "s.pcraft", &ExportOptions::default()).unwrap().bytes;
    let r = import("s.pcraft", &bytes).unwrap();
    assert!(r.document.color_samplers.is_empty());
    assert!(r.warnings.iter().any(|w| w.contains("color sampler")), "{:?}", r.warnings);
    assert!(r.document.metadata.psd_resources.iter().any(|(id, _, data)| *id == COLOR_SAMPLERS && **data == bad), "kept unchanged");
    // Readable records, or a document with points of its own, give no warning.
    let readable = import("s.pcraft", &export(&doc(ColorMode::Rgb), "s.pcraft", &ExportOptions::default()).unwrap().bytes).unwrap();
    assert!(readable.warnings.iter().all(|w| !w.contains("color sampler")), "{:?}", readable.warnings);
}

/// What a PSD holding `resources` opens with, and the warnings.
fn opened(resources: Vec<(u16, Vec<u8>)>) -> (Document, Vec<String>) {
    let mut d = doc(ColorMode::Rgb);
    d.color_samplers.clear();
    let bytes = export(&d, "s.psd", &ExportOptions::default()).unwrap().bytes;
    let mut f = craft_psd::PsdFile::from_bytes(&bytes).unwrap();
    assert!(f.resources.iter().all(|r| ![COLOR_SAMPLERS, COLOR_SAMPLERS_OLD].contains(&r.id)), "no points, no records");
    f.resources.extend(resources.into_iter().map(|(id, data)| ImageResource::new(id, data)));
    let r = import("s.psd", &f.to_bytes().unwrap()).unwrap();
    (r.document, r.warnings)
}

#[test]
fn the_newer_record_wins_and_the_legacy_one_is_enough() {
    let (old, new) = (to_legacy_bytes(&POINTS[..1]), to_bytes(&POINTS[1..2]));
    let points = |r| opened(r).0.color_samplers;
    assert_eq!(points(vec![(COLOR_SAMPLERS_OLD, old.clone()), (COLOR_SAMPLERS, new)]), POINTS[1..2]);
    assert_eq!(points(vec![(COLOR_SAMPLERS_OLD, old.clone())]), POINTS[..1]);
    assert_eq!(points(vec![(COLOR_SAMPLERS, vec![0, 0, 0, 3, 0]), (COLOR_SAMPLERS_OLD, old.clone())]), POINTS[..1], "a damaged 1073");
    assert!(points(vec![(COLOR_SAMPLERS_OLD, old), (COLOR_SAMPLERS, to_bytes(&[]))]).is_empty(), "an empty 1073");
    // Off the canvas, or past the most a document holds: dropped.
    assert_eq!(points(vec![(COLOR_SAMPLERS, to_bytes(&[[120.0, 5.0], [-1.0, 5.0], [5.0, 5.0]]))]), [[5.0, 5.0]]);
    assert_eq!(points(vec![(COLOR_SAMPLERS, to_bytes(&[[5.0, 5.0]; 12]))]).len(), photocraft_doc::MAX_COLOR_SAMPLERS);
}

/// Damaged records open without points and with a warning; a PSD save writes them back until the document has points.
#[test]
fn a_damaged_record_warns_and_is_kept_until_replaced() {
    let bad = vec![0, 0, 0, 3, 255, 255, 255, 255, 1];
    let (mut d, warnings) = opened(vec![(COLOR_SAMPLERS, bad.clone())]);
    assert!(d.color_samplers.is_empty());
    assert!(warnings.iter().any(|w| w.contains("color sampler")), "{warnings:?}");
    let records = |d: &Document| {
        let f = craft_psd::PsdFile::from_bytes(&export(d, "s.psd", &ExportOptions::default()).unwrap().bytes).unwrap();
        f.resources.into_iter().filter(|r| r.id == COLOR_SAMPLERS).map(|r| r.data).collect::<Vec<_>>()
    };
    assert_eq!(records(&d), [bad]);
    d.color_samplers = POINTS.to_vec();
    assert_eq!(records(&d), [to_bytes(&POINTS)]);
}
