//! #15124: PSD and layered TIFF saves rewrite `PixelXDimension`/`PixelYDimension` in retained
//! image resource 1059 (EXIF data 3) to match the saved document's size, or drop the resource
//! when it cannot be corrected safely.

use std::sync::Arc;

use craft_psd::{ColorMode as PsdMode, Compression, Header, ImageData, ImageResource, PsdFile, Version};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_geom::{Rect, Size};
use photocraft_io::{ExportOptions, export, import};

const EXIF_DATA_3: u16 = 1059;
const PIXEL_X: u16 = 40962;
const PIXEL_Y: u16 = 40963;
const SHORT: u16 = 3;
const LONG: u16 = 4;

/// A classic TIFF EXIF block: IFD0 has Make ("Sony") and an Exif IFD pointer; the Exif IFD holds
/// `(tag, field_type, value)` entries with count 1.
fn exif_block(big_endian: bool, entries: &[(u16, u16, u32)]) -> Vec<u8> {
    let u16b = |v: u16| if big_endian { v.to_be_bytes() } else { v.to_le_bytes() };
    let u32b = |v: u32| if big_endian { v.to_be_bytes() } else { v.to_le_bytes() };
    let mut v = if big_endian { b"MM\0*".to_vec() } else { b"II*\0".to_vec() };
    v.extend(u32b(8));
    // IFD0 at 8: 2 entries + next-IFD pointer -> Exif IFD starts at 8 + 2 + 24 + 4 = 38.
    v.extend(u16b(2));
    // Make (0x010F), ASCII, count 4, inline "Sony"
    v.extend(u16b(0x010F));
    v.extend(u16b(2));
    v.extend(u32b(4));
    v.extend(b"Sony");
    // ExifIFD (34665), LONG, count 1, offset 38
    v.extend(u16b(34665));
    v.extend(u16b(LONG));
    v.extend(u32b(1));
    v.extend(u32b(38));
    v.extend(u32b(0));
    // Exif IFD
    v.extend(u16b(entries.len() as u16));
    for &(tag, ty, value) in entries {
        v.extend(u16b(tag));
        v.extend(u16b(ty));
        v.extend(u32b(1));
        if ty == SHORT {
            v.extend(u16b(value as u16));
            v.extend([0, 0]);
        } else {
            v.extend(u32b(value));
        }
    }
    v.extend(u32b(0));
    v
}

/// A small RGB document with one opaque layer.
fn rgb_doc(width: u32, height: u32) -> Document {
    let mut doc = Document::new("photo", Size::new(width, height), ColorMode::Rgb, SampleType::U8);
    let fmt = doc.pixel_format();
    let mut layer = Layer::raster("Layer 1", fmt);
    layer.surface_mut().unwrap().fill_rect(Rect::new(0, 0, width as i32, height as i32), &[0.7, 0.5, 0.25, 1.0]);
    doc.layers.push(layer);
    doc
}

#[test]
fn psd_save_updates_pixel_size_in_retained_resource_1059() {
    for (big_endian, prefix) in [(false, false), (true, true)] {
        let mut raw = if prefix { b"Exif\0\0".to_vec() } else { Vec::new() };
        raw.extend(exif_block(big_endian, &[(PIXEL_X, SHORT, 8192), (PIXEL_Y, LONG, 5464)]));

        let mut doc = rgb_doc(12, 8);
        doc.metadata.psd_resources.push((EXIF_DATA_3, String::new(), Arc::new(raw)));

        let saved = export(&doc, "photo.psd", &ExportOptions::default()).unwrap().bytes;
        let psd = PsdFile::from_bytes(&saved).unwrap();
        let res = psd.resources.iter().find(|r| r.id == EXIF_DATA_3).expect("resource 1059 kept");
        let meta = craft_metadata::read_exif(&res.data);
        assert_eq!((meta.width, meta.height), (Some(12), Some(8)), "big_endian={big_endian}, prefix={prefix}");
        assert_eq!(meta.make.as_deref(), Some("Sony"));
    }
}

#[test]
fn layered_tiff_save_updates_pixel_size_in_retained_resource_1059() {
    let raw = exif_block(false, &[(PIXEL_X, LONG, 8192), (PIXEL_Y, LONG, 5464)]);
    let mut doc = rgb_doc(14, 9);
    doc.metadata.psd_resources.push((EXIF_DATA_3, String::new(), Arc::new(raw)));

    let opts = ExportOptions { tiff_layers: true, ..Default::default() };
    let tiff = export(&doc, "photo.tif", &opts).unwrap().bytes;
    let back = import("photo.tif", &tiff).unwrap().document;
    let (_, _, data) = back.metadata.psd_resources.iter().find(|(id, _, _)| *id == EXIF_DATA_3).expect("resource 1059 survives layered TIFF");
    let meta = craft_metadata::read_exif(data);
    assert_eq!((meta.width, meta.height), (Some(14), Some(9)));
    assert_eq!(meta.make.as_deref(), Some("Sony"));
}

#[test]
fn layerless_multichannel_psd_save_updates_pixel_size_in_retained_resource_1059() {
    let raw = exif_block(true, &[(PIXEL_X, LONG, 6000), (PIXEL_Y, LONG, 4000)]);
    let header = Header::new(Version::Psd, 10, 6, 1, 8, PsdMode::Multichannel);
    let mut src = PsdFile {
        header,
        color_mode_data: Vec::new(),
        resources: vec![ImageResource::new(EXIF_DATA_3, raw)],
        layer_info: None,
        global_layer_mask: None,
        global_blocks: Vec::new(),
        layer_mask_trailing: Vec::new(),
        image_data: ImageData::new(Compression::Raw, vec![200u8; 60]),
        layer_info_placement: craft_psd::file::LayerInfoPlacement::Section,
        write_as_psb: false,
    };
    let doc = import("multi.psd", &src.to_bytes().unwrap()).unwrap().document;
    // Also ensure an invalid 1059 in the layerless path is dropped.
    let saved = export(&doc, "multi.psd", &ExportOptions::default()).unwrap().bytes;
    let psd = PsdFile::from_bytes(&saved).unwrap();
    let res = psd.resources.iter().find(|r| r.id == EXIF_DATA_3).expect("resource 1059 kept");
    let meta = craft_metadata::read_exif(&res.data);
    assert_eq!((meta.width, meta.height), (Some(10), Some(6)));
    assert_eq!(meta.make.as_deref(), Some("Sony"));

    src.resources = vec![ImageResource::new(EXIF_DATA_3, b"not exif".to_vec())];
    let doc_bad = import("multi-bad.psd", &src.to_bytes().unwrap()).unwrap().document;
    let saved_bad = export(&doc_bad, "multi-bad.psd", &ExportOptions::default()).unwrap().bytes;
    let psd_bad = PsdFile::from_bytes(&saved_bad).unwrap();
    assert!(psd_bad.resources.iter().all(|r| r.id != EXIF_DATA_3), "malformed 1059 dropped in layerless PSD");
}

#[test]
fn malformed_or_unrewritable_resource_1059_is_dropped() {
    let valid = exif_block(false, &[(PIXEL_X, LONG, 8192), (PIXEL_Y, LONG, 5464)]);
    // Truncated inside the Exif IFD.
    let truncated = valid[..valid.len() - 10].to_vec();
    // Multi-value PixelXDimension (count = 2) that exif_with_pixel_size does not rewrite.
    let mut multi_value = valid.clone();
    multi_value[40 + 4..40 + 8].copy_from_slice(&2u32.to_le_bytes());
    // Malformed ExifIFD pointer (count = 2).
    let mut bad_ptr = valid.clone();
    bad_ptr[26..30].copy_from_slice(&2u32.to_le_bytes());

    let cases: [(&str, Vec<u8>); 4] = [
        ("garbage", b"not a tiff stream".to_vec()),
        ("truncated", truncated),
        ("multi-value PixelXDimension", multi_value),
        ("malformed ExifIFD pointer", bad_ptr),
    ];

    for (label, payload) in cases {
        let mut doc = rgb_doc(12, 8);
        doc.metadata.psd_resources.push((EXIF_DATA_3, String::new(), Arc::new(payload)));
        let saved = export(&doc, "photo.psd", &ExportOptions::default()).unwrap().bytes;
        let psd = PsdFile::from_bytes(&saved).unwrap();
        assert!(psd.resources.iter().all(|r| r.id != EXIF_DATA_3), "{label}: resource 1059 should be dropped");
    }
}

#[test]
fn resource_1059_without_exif_ifd_is_preserved() {
    // Minimal little-endian TIFF with IFD0 Make "Sony" and no Exif IFD.
    let mut raw = b"II*\0".to_vec();
    raw.extend(8u32.to_le_bytes());
    raw.extend(1u16.to_le_bytes());
    raw.extend(0x010Fu16.to_le_bytes());
    raw.extend(2u16.to_le_bytes());
    raw.extend(4u32.to_le_bytes());
    raw.extend(b"Sony");
    raw.extend(0u32.to_le_bytes());

    let mut doc = rgb_doc(12, 8);
    doc.metadata.psd_resources.push((EXIF_DATA_3, String::new(), Arc::new(raw.clone())));

    let saved = export(&doc, "photo.psd", &ExportOptions::default()).unwrap().bytes;
    let psd = PsdFile::from_bytes(&saved).unwrap();
    let res = psd.resources.iter().find(|r| r.id == EXIF_DATA_3).expect("resource 1059 kept");
    assert_eq!(res.data, raw);
}
