//! #27842: Document Sizes values for Indexed and Bitmap documents, the Background and smart objects.

use photocraft_doc::ColorMode;
use serde_json::json;

use super::document_sizes;

fn session() -> photocraft_engine::Session {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 40, "height": 24, "background": "white"})).unwrap();
    s
}

#[test]
fn the_flattened_size_counts_indexed_bytes_and_bitmap_bits() {
    let mut doc = (*session().active().unwrap().doc).clone();
    for (mode, flat) in [
        (ColorMode::Indexed, 40 * 24),
        (ColorMode::Bitmap, 40 * 24 / 8),
        (ColorMode::Grayscale, 40 * 24),
        (ColorMode::Rgb, 40 * 24 * 3),
        (ColorMode::Cmyk, 40 * 24 * 4),
    ] {
        doc.mode = mode;
        assert_eq!(document_sizes(&doc), (flat, 0), "{mode:?} with only a Background");
    }
}

#[test]
fn a_bitmap_width_that_is_not_a_multiple_of_8_keeps_the_general_formula() {
    let mut doc = (*session().active().unwrap().doc).clone();
    doc.mode = ColorMode::Bitmap;
    doc.size.width = 41;
    let bpc = (doc.depth.bits() / 8).max(1) as u64;
    let channels = doc.mode.color_channels().max(1) as u64;
    assert_eq!(document_sizes(&doc), (41 * 24 * channels * bpc, 0));
}

#[test]
fn a_smart_object_counts_in_the_layered_size_and_the_background_does_not() {
    let mut s = session();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"color": "#336699"})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert_eq!(document_sizes(&s.active().unwrap().doc), (40 * 24 * 3, 40 * 24 * 4));
}
