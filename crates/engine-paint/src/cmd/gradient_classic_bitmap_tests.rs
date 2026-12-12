//! #17540: `paint.gradient` refuses Bitmap documents with the gradient tool's Bitmap alert text
//! before validating its params, leaving pixels and History unchanged. RGB, Grayscale, CMYK, Lab,
//! Multichannel and Duotone documents keep painting as today.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, Size};
use serde_json::json;

use super::GRADIENT_BITMAP_ERROR;
use crate::Session;

fn active_surface(s: &Session) -> photocraft_raster::Surface {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().clone()
}

#[test]
fn paint_gradient_refuses_bitmap_before_param_validation_and_leaves_document_unchanged() {
    let mut s = crate::session();
    s.add_document(Document::with_background("t", Size::new(64, 32), ColorMode::Bitmap, SampleType::U8, Color::WHITE), None);
    let before = active_surface(&s);
    let steps = s.active().unwrap().history.past_len();

    // Missing `from`/`to` params: Bitmap refusal comes before param validation and never panics.
    let err = s.execute("paint.gradient", json!({})).unwrap_err().to_string();
    assert_eq!(err, GRADIENT_BITMAP_ERROR, "empty params still return the Bitmap alert");

    // Valid gradient params: same Bitmap refusal, pixels and History untouched.
    let err = s.execute("paint.gradient", json!({"from": [0, 16], "to": [64, 16], "colors": ["#000000", "#ffffff"]})).unwrap_err().to_string();
    assert_eq!(err, GRADIENT_BITMAP_ERROR);
    assert_eq!(active_surface(&s), before, "no grey values written into the 1-bit image");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no History state added");
}

#[test]
fn other_colour_modes_keep_painting_gradients() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab, ColorMode::Multichannel, ColorMode::Duotone] {
        let mut s = crate::session();
        s.add_document(Document::with_background("t", Size::new(32, 16), mode, SampleType::U8, Color::WHITE), None);
        let steps = s.active().unwrap().history.past_len();
        s.execute("paint.gradient", json!({"from": [0, 8], "to": [32, 8], "colors": ["#000000", "#ffffff"]})).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{mode:?}: painted one History state");
    }
}

#[test]
fn a_mask_target_in_a_bitmap_document_keeps_painting_the_gradient() {
    let mut s = crate::session();
    s.add_document(Document::with_background("t", Size::new(64, 32), ColorMode::Bitmap, SampleType::U8, Color::WHITE), None);
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    let params = json!({"from": [0, 16], "to": [64, 16], "colors": ["#000000", "#ffffff"], "dither": false, "target": "mask"});
    let result = s.execute("paint.gradient", params);
    result.unwrap_or_else(|e| panic!("a mask target is not refused: {e}"));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "the mask took the gradient as one History state");
}
