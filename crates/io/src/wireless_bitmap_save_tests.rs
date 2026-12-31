//! #30977: Save a Copy writes a Bitmap mode document as a Wireless Bitmap, at once and with no
//! options: `00 00`, the width and height, then 1 bit per pixel in rows padded to bytes, 0 = black.
//! Other modes get a message instead.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerContent, Size};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{ExportOptions, IoError, export};

/// A white Bitmap document of `w` x `h` px with `black` rectangles `(x, y, w, h)`.
fn bitmap(w: u32, h: u32, black: &[(i32, i32, i32, i32)]) -> Document {
    let mut doc = Document::new("t", Size::new(w, h), ColorMode::Bitmap, SampleType::U8);
    let mut surface = Surface::with_default(doc.pixel_format(), &[1.0, 1.0]);
    for &(x, y, rw, rh) in black {
        surface.fill_rect(Rect::new(x, y, x + rw, y + rh), &[0.0, 1.0]);
    }
    doc.layers.push(Layer::new("Background", LayerContent::Raster(surface)));
    doc
}

fn save(doc: &Document, name: &str) -> Result<Vec<u8>, IoError> {
    export(doc, name, &ExportOptions::default()).map(|r| r.bytes)
}

/// The measured file: 64 x 48 px is 4 header bytes and 48 rows of 8, 388 bytes, 0 = black.
#[test]
fn a_64_by_48_bitmap_document_is_388_bytes_with_the_measured_header() {
    let doc = bitmap(64, 48, &[(0, 0, 32, 48)]);
    let bytes = save(&doc, "copy.wbmp").unwrap();
    assert_eq!(bytes.len(), 388);
    assert_eq!(bytes[..4], [0x00, 0x00, 0x40, 0x30]);
    for row in bytes[4..].chunks(8) {
        assert_eq!(row, [0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff], "left half black (0), right half white (1)");
    }
}

/// Rows are padded to whole bytes and the leftmost pixel is the top bit.
#[test]
fn rows_are_padded_and_the_first_pixel_is_the_top_bit() {
    let doc = bitmap(10, 2, &[(0, 0, 1, 1), (9, 1, 1, 1)]);
    let bytes = save(&doc, "copy.wbmp").unwrap();
    assert_eq!(bytes, [0x00, 0x00, 10, 2, 0x7f, 0xc0, 0xff, 0x80]);
}

/// A name in capitals, or a path, still picks the format by its extension.
#[test]
fn the_extension_is_read_in_any_case_from_a_path() {
    let doc = bitmap(8, 1, &[]);
    for name in ["COPY.WBMP", "/some/dir/copy.Wbmp"] {
        assert_eq!(save(&doc, name).unwrap(), [0x00, 0x00, 8, 1, 0xff], "{name}");
    }
}

/// Sizes past 127 px take several header bytes: 7 bits each, high bit set on all but the last.
#[test]
fn sizes_past_127_px_use_multi_byte_header_fields() {
    let bytes = save(&bitmap(128, 1, &[]), "wide.wbmp").unwrap();
    assert_eq!(bytes[..5], [0x00, 0x00, 0x81, 0x00, 0x01]);
    assert_eq!(bytes.len(), 5 + 16);
    let bytes = save(&bitmap(1, 16_384, &[]), "tall.wbmp").unwrap();
    assert_eq!(bytes[..6], [0x00, 0x00, 0x01, 0x81, 0x80, 0x00]);
    assert_eq!(bytes.len(), 6 + 16_384);
}

/// A transparent pixel is white, as under a flattened image.
#[test]
fn transparent_pixels_are_white() {
    let mut doc = bitmap(8, 1, &[]);
    doc.layers[0].content = LayerContent::Raster(Surface::new(doc.pixel_format()));
    assert_eq!(save(&doc, "copy.wbmp").unwrap(), [0x00, 0x00, 8, 1, 0xff]);
}

/// Every other mode gets a message that says what to do, not a file or a panic.
#[test]
fn other_modes_get_a_clear_message() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab, ColorMode::Indexed, ColorMode::Multichannel, ColorMode::Duotone] {
        let doc = Document::new("t", Size::new(8, 8), mode, SampleType::U8);
        match save(&doc, "copy.wbmp") {
            Err(IoError::Unsupported(message)) => assert!(message.contains("Bitmap mode"), "{mode:?}: {message}"),
            other => panic!("{mode:?}: {other:?}"),
        }
    }
}

/// Sizes the format can name but a save can't hold, and an empty canvas, are refused, not
/// allocated or panicked on.
#[test]
fn absurd_and_empty_sizes_are_refused() {
    for (w, h) in [(0, 8), (8, 0), (1 << 20, 1 << 10), (u32::MAX, u32::MAX), (u32::MAX, 1)] {
        let doc = Document::new("t", Size::new(w, h), ColorMode::Bitmap, SampleType::U8);
        assert!(matches!(save(&doc, "copy.wbmp"), Err(IoError::Unsupported(_))), "{w} x {h}");
    }
}

/// Without a layer the canvas is blank paper: white, not an error.
#[test]
fn a_document_without_layers_is_all_white() {
    let doc = Document::new("t", Size::new(8, 2), ColorMode::Bitmap, SampleType::U8);
    assert_eq!(save(&doc, "copy.wbmp").unwrap(), [0x00, 0x00, 8, 2, 0xff, 0xff]);
}
