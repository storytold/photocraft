//! #29377: the header Raw Options kept from an opened file (Retain When Saving) is written back
//! unchanged in front of the pixels when the document is saved as raw pixels.

use std::sync::Arc;

use photocraft_geom::Rect;

use crate::photoshop_raw::{ByteOrder, RawLayout, RawSaveOptions, import};
use crate::{ExportOptions, IoError, export};

/// The measured file: 100 header bytes, all 255, then 64 pixel bytes 0, 4, 8, ... 252.
fn measured_file() -> Vec<u8> {
    let mut bytes = vec![255u8; 100];
    bytes.extend((0..64u32).map(|i| (i * 4) as u8));
    bytes
}

/// Open As: 8 × 8, one channel, 8 bits, Header Size 100.
fn layout() -> RawLayout {
    RawLayout { width: 8, height: 8, channels: 1, depth: 8, byte_order: ByteOrder::Mac, interleaved: true, header: 100 }
}

fn save(doc: &photocraft_doc::Document, header: &[u8]) -> Result<Vec<u8>, IoError> {
    let raw = RawSaveOptions { header: Arc::from(header.to_vec()), interleaved: true };
    export(doc, "copy.raw", &ExportOptions { raw: Some(raw), ..Default::default() }).map(|r| r.bytes)
}

#[test]
fn the_164_byte_file_comes_back_byte_for_byte_with_its_header_kept() {
    let file = measured_file();
    assert_eq!(file.len(), 164);
    let doc = import("measured.raw", &file, &layout()).unwrap().document;
    let saved = save(&doc, &file[..100]).unwrap();
    assert_eq!(saved, file);
    assert_eq!((saved[0], saved[100], saved[101]), (255, 0, 4));
}

#[test]
fn without_a_kept_header_only_the_last_64_bytes_are_written() {
    let file = measured_file();
    let doc = import("measured.raw", &file, &layout()).unwrap().document;
    assert_eq!(save(&doc, &[]).unwrap(), file[100..]);
}

#[test]
fn after_an_edit_the_header_is_unchanged_and_the_new_pixels_follow() {
    let file = measured_file();
    let mut doc = import("measured.raw", &file, &layout()).unwrap().document;
    // A header that is not all one value, to see every byte kept in its place.
    let header: Vec<u8> = (0..100u8).map(|i| i.wrapping_mul(7)).collect();
    let photocraft_doc::LayerContent::Raster(surface) = &mut doc.layers[0].content else { panic!("a raster Background") };
    surface.fill_rect(Rect::new(0, 0, 8, 1), &[1.0, 1.0]);
    let saved = save(&doc, &header).unwrap();
    assert_eq!(saved.len(), 164);
    assert_eq!(saved[..100], header[..]);
    assert_eq!(saved[100..108], [255; 8], "the edited first row");
    assert_eq!(saved[108..], file[108..], "the other rows as opened");
}

#[test]
fn a_raw_name_without_raw_options_stays_an_unknown_format() {
    // Save, Save As and the exports pass no raw options: they keep failing as before.
    let doc = import("measured.raw", &measured_file(), &layout()).unwrap().document;
    let err = export(&doc, "copy.raw", &ExportOptions::default()).unwrap_err();
    assert!(matches!(err, IoError::UnknownFormat(_)), "{err}");
}
