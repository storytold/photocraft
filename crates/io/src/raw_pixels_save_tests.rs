//! #31049: Save a Copy writes headerless raw pixels: an optional header, then the flattened image
//! at 8 bits, interleaved or plane after plane. Documents the writer can't hold yet are refused.

use std::sync::Arc;

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{AlphaChannel, Document, Layer, LayerContent, Size};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::photoshop_raw::{ByteOrder, MAX_SAVE_HEADER, RawLayout, RawSaveOptions, check_writable, import};
use crate::{ExportOptions, IoError, export};

/// A document of `w` × `h` px with one opaque Background filled with `fill` (colour, then alpha).
fn document(w: u32, h: u32, mode: ColorMode, depth: SampleType, fill: &[f32]) -> Document {
    let mut doc = Document::new("t", Size::new(w, h), mode, depth);
    let mut surface = Surface::with_default(doc.pixel_format(), fill);
    surface.fill_rect(Rect::new(0, 0, w as i32, h as i32), fill);
    doc.layers.push(Layer::new("Background", LayerContent::Raster(surface)));
    doc
}

/// The measured document: 64 × 48 px, RGB at 8 bits, here with a colour whose channels differ.
fn rgb() -> Document {
    let mut doc = document(64, 48, ColorMode::Rgb, SampleType::U8, &[1.0, 0.0, 0.0, 1.0]);
    // The first pixel differs from the rest, to see where each of its channels lands.
    let LayerContent::Raster(surface) = &mut doc.layers[0].content else { panic!("a raster Background") };
    surface.fill_rect(Rect::new(0, 0, 1, 1), &[0.0, 1.0, 0.0, 1.0]);
    doc
}

fn save(doc: &Document, header: u64, interleaved: bool) -> Result<Vec<u8>, IoError> {
    let raw = RawSaveOptions { header: RawSaveOptions::zero_header(header).expect("a header within the range"), interleaved };
    export(doc, "copy.raw", &ExportOptions { raw: Some(raw), ..Default::default() }).map(|r| r.bytes)
}

#[test]
fn the_measured_rgb_document_with_the_longest_header_is_41984_bytes() {
    let bytes = save(&rgb(), 32768, true).unwrap();
    assert_eq!(bytes.len(), 41984);
    assert_eq!(bytes.len() - 32768, 9216);
}

#[test]
fn interleaved_order_is_r_g_b_per_pixel() {
    for header in [0u64, 7] {
        let bytes = save(&rgb(), header, true).unwrap();
        assert_eq!(bytes.len() as u64, 9216 + header);
        let pixels = &bytes[header as usize..];
        assert_eq!(pixels[..6], [0, 255, 0, 255, 0, 0], "the green first pixel, then a red one");
        assert!(pixels[3..].chunks(3).all(|px| px == [255, 0, 0]));
    }
}

#[test]
fn non_interleaved_order_is_all_r_then_all_g_then_all_b() {
    for header in [0u64, 7] {
        let bytes = save(&rgb(), header, false).unwrap();
        assert_eq!(bytes.len() as u64, 9216 + header);
        let (r, rest) = bytes[header as usize..].split_at(3072);
        let (g, b) = rest.split_at(3072);
        assert_eq!((r[0], g[0], b[0]), (0, 255, 0), "the green first pixel leads each plane");
        assert!(r[1..].iter().all(|v| *v == 255) && g[1..].iter().all(|v| *v == 0) && b.iter().skip(1).all(|v| *v == 0));
    }
}

#[test]
fn a_grayscale_document_comes_back_exactly_through_the_reader_with_the_same_size_and_header() {
    let mut doc = document(5, 3, ColorMode::Grayscale, SampleType::U8, &[0.0, 1.0]);
    let LayerContent::Raster(surface) = &mut doc.layers[0].content else { panic!("a raster Background") };
    for (i, value) in [0u8, 1, 2, 127, 128, 254, 255, 13, 77, 200, 31, 99, 150, 250, 5].into_iter().enumerate() {
        let (x, y) = ((i % 5) as i32, (i / 5) as i32);
        surface.fill_rect(Rect::new(x, y, x + 1, y + 1), &[f32::from(value) / 255.0, 1.0]);
    }
    for (header, interleaved) in [(0u64, true), (12, true), (12, false)] {
        let bytes = save(&doc, header, interleaved).unwrap();
        assert_eq!(bytes.len() as u64, header + 15);
        assert_eq!(bytes[header as usize..], [0u8, 1, 2, 127, 128, 254, 255, 13, 77, 200, 31, 99, 150, 250, 5], "one channel has one order");
        assert!(bytes[..header as usize].iter().all(|b| *b == 0), "a header of a typed size is zero bytes");
        let layout = RawLayout { width: 5, height: 3, channels: 1, depth: 8, byte_order: ByteOrder::Mac, interleaved: true, header };
        let back = import("copy.raw", &bytes, &layout).unwrap().document;
        assert_eq!((back.size.width, back.size.height, back.mode, back.depth), (5, 3, ColorMode::Grayscale, SampleType::U8));
        assert_eq!(save(&back, header, interleaved).unwrap(), bytes);
    }
}

#[test]
fn layers_over_an_opaque_background_are_flattened() {
    let mut doc = document(4, 2, ColorMode::Grayscale, SampleType::U8, &[0.0, 1.0]);
    let mut top = Surface::new(doc.pixel_format());
    top.fill_rect(Rect::new(0, 0, 2, 2), &[1.0, 1.0]);
    doc.layers.push(Layer::new("Layer 1", LayerContent::Raster(top)));
    assert_eq!(save(&doc, 0, true).unwrap(), [255, 255, 0, 0, 255, 255, 0, 0]);
}

#[test]
fn a_header_past_the_measured_range_has_no_bytes() {
    assert_eq!(MAX_SAVE_HEADER, 32768);
    assert_eq!(RawSaveOptions::zero_header(32768).map(|h| h.len()), Some(32768));
    assert!(RawSaveOptions::zero_header(32769).is_none());
    assert!(RawSaveOptions::zero_header(99_999_999).is_none());
    assert!(RawSaveOptions::zero_header(u64::MAX).is_none());
}

/// What the measurement did not cover is refused with a message, and no bytes come back.
#[test]
fn documents_the_writer_cannot_hold_yet_are_refused_with_a_message() {
    let refused = |doc: &Document, expect: &str| {
        let err = save(doc, 0, true).unwrap_err();
        assert!(matches!(err, IoError::Unsupported(_)), "{err}");
        assert!(err.to_string().contains("raw pixels can't hold this document yet") && err.to_string().contains(expect), "{err}");
    };
    // 16 and 32 bits: the byte order was not measured.
    for depth in [SampleType::U16, SampleType::F32] {
        refused(&document(4, 4, ColorMode::Rgb, depth, &[1.0, 0.0, 0.0, 1.0]), "8 bits");
        refused(&document(4, 4, ColorMode::Grayscale, depth, &[0.5, 1.0]), "8 bits");
    }
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        let doc = Document::new("t", Size::new(4, 4), mode, SampleType::U8);
        assert!(check_writable(&doc).is_err());
        refused(&doc, "Grayscale and RGB");
    }
    // Alpha channels: where they go was not measured.
    let mut with_alpha = document(4, 4, ColorMode::Rgb, SampleType::U8, &[1.0, 0.0, 0.0, 1.0]);
    with_alpha.channels.push(AlphaChannel::new("Alpha 1", Surface::new(photocraft_color::PixelFormat::GRAY8)));
    refused(&with_alpha, "alpha and spot channels");
    // Transparency: Save Transparency was not measured.
    let mut transparent = Document::new("t", Size::new(4, 4), ColorMode::Rgb, SampleType::U8);
    let mut surface = Surface::new(transparent.pixel_format());
    surface.fill_rect(Rect::new(0, 0, 2, 2), &[1.0, 0.0, 0.0, 1.0]);
    transparent.layers.push(Layer::new("Layer 1", LayerContent::Raster(surface)));
    refused(&transparent, "transparent pixels");
}

#[test]
fn the_documents_the_writer_holds_pass_the_check() {
    assert!(check_writable(&document(4, 4, ColorMode::Rgb, SampleType::U8, &[1.0, 0.0, 0.0, 1.0])).is_ok());
    assert!(check_writable(&document(4, 4, ColorMode::Grayscale, SampleType::U8, &[0.5, 1.0])).is_ok());
    let _: Arc<[u8]> = RawSaveOptions::default().header;
    assert!(RawSaveOptions::default().interleaved, "Interleaved Order is the starting choice");
}
