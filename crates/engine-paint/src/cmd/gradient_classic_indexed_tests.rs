//! #17536: `paint.gradient` refuses Indexed Color documents with the gradient tool's Indexed Color
//! alert text before validating its params, leaving pixels and History unchanged. Duotone,
//! Multichannel, RGB, Grayscale, CMYK and Lab documents keep today's behaviour here.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{ColorTable, Document, Size};
use serde_json::json;

use super::GRADIENT_INDEXED_ERROR;
use crate::Session;

fn active_surface(s: &Session) -> photocraft_raster::Surface {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().clone()
}

#[test]
fn paint_gradient_refuses_indexed_before_param_validation_and_leaves_document_unchanged() {
    let mut s = crate::session();
    let mut doc = Document::with_background("idx", Size::new(64, 32), ColorMode::Indexed, SampleType::U8, Color::WHITE);
    doc.color_table = Some(ColorTable { colors: vec![[0, 0, 0], [255, 255, 255]], transparent: None });
    s.add_document(doc, None);
    let before = active_surface(&s);
    let steps = s.active().unwrap().history.past_len();

    // Missing `from`/`to` params: Indexed Color refusal comes before param validation and never panics.
    let err = s.execute("paint.gradient", json!({})).unwrap_err().to_string();
    assert_eq!(err, GRADIENT_INDEXED_ERROR, "empty params still return the Indexed Color alert");

    // Valid gradient params: same Indexed Color refusal, pixels and History untouched.
    let err = s.execute("paint.gradient", json!({"from": [0, 16], "to": [64, 16], "colors": ["#000000", "#ffffff"]})).unwrap_err().to_string();
    assert_eq!(err, GRADIENT_INDEXED_ERROR);
    assert_eq!(active_surface(&s), before, "no pixels written");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no History state added");
}

#[test]
fn other_colour_modes_keep_todays_behaviour() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab, ColorMode::Duotone, ColorMode::Multichannel] {
        let mut s = crate::session();
        s.add_document(Document::with_background("t", Size::new(32, 16), mode, SampleType::U8, Color::WHITE), None);
        let steps = s.active().unwrap().history.past_len();
        s.execute("paint.gradient", json!({"from": [0, 8], "to": [32, 8], "colors": ["#000000", "#ffffff"]})).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{mode:?}: painted one History state");
    }
    // Bitmap is refused with its own alert since #17540 (`gradient_classic_bitmap_tests`).
    let mut bitmap = crate::session();
    bitmap.add_document(Document::with_background("bm", Size::new(32, 16), ColorMode::Bitmap, SampleType::U8, Color::WHITE), None);
    let err = bitmap.execute("paint.gradient", json!({"from": [0, 8], "to": [32, 8], "colors": ["#000000", "#ffffff"]})).unwrap_err().to_string();
    assert_eq!(err, super::GRADIENT_BITMAP_ERROR);
    // Incomplete params in an RGB document still fail on the missing params.
    let mut rgb = crate::session();
    rgb.add_document(Document::with_background("rgb", Size::new(32, 16), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
    let err = rgb.execute("paint.gradient", json!({})).unwrap_err().to_string();
    assert_ne!(err, GRADIENT_INDEXED_ERROR, "RGB incomplete params fail on params, not colour mode");
}

#[test]
fn a_mask_target_in_an_indexed_document_keeps_painting_the_gradient() {
    let mut s = crate::session();
    let mut doc = Document::with_background("idx", Size::new(64, 32), ColorMode::Indexed, SampleType::U8, Color::WHITE);
    doc.color_table = Some(ColorTable { colors: vec![[0, 0, 0], [255, 255, 255]], transparent: None });
    // New Layer is refused in this mode, so the document is built with a masked layer, as a file can carry one.
    let mut layer = photocraft_doc::Layer::new("masked", photocraft_doc::LayerContent::Raster(photocraft_doc::Surface::new(doc.pixel_format())));
    layer.mask = Some(photocraft_doc::LayerMask::reveal_all());
    doc.layers.push(layer);
    s.add_document(doc, None);
    let steps = s.active().unwrap().history.past_len();
    let params = json!({"from": [0, 16], "to": [64, 16], "colors": ["#000000", "#ffffff"], "dither": false, "target": "mask"});
    s.execute("paint.gradient", params).unwrap_or_else(|e| panic!("a mask target is not refused: {e}"));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "the mask took the gradient as one History state");
}

/// The refusal runs as the command is admitted, before a moved floating selection drops: the piece
/// still floats and no Move step is added.
#[test]
fn a_refused_indexed_gradient_leaves_a_floating_selection_floating() {
    let mut s = crate::session();
    let mut doc = Document::with_background("idx", Size::new(64, 32), ColorMode::Indexed, SampleType::U8, Color::WHITE);
    doc.color_table = Some(ColorTable { colors: vec![[0, 0, 0], [255, 255, 255]], transparent: None });
    s.add_document(doc, None);
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 4, "dy": 0})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    let err = s.execute("paint.gradient", json!({"from": [0, 16], "to": [64, 16], "colors": ["#000000", "#ffffff"]})).unwrap_err().to_string();
    assert_eq!(err, GRADIENT_INDEXED_ERROR);
    assert!(s.active().unwrap().floating.is_some(), "the piece still floats");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no Move step");
}
