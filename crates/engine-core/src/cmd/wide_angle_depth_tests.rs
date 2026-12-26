//! Adaptive Wide Angle is greyed and refused in a 32-bit RGB document (#27519). The measured 8- and 16-bit documents keep
//! it, and so does 32-bit Grayscale, which was not measured.

use photocraft_raster::from_rgba;
use serde_json::json;

use super::{LENS, WIDE};
use crate::{EngineError, Session};

/// A document of `mode` and `depth` with a pixel layer, opaque on the left half, above its Background.
fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "mode": mode, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let px = from_rgba(&surf.format(), [0.5, 0.5, 0.5, 1.0]);
        (0..40).flat_map(|y| (0..30).map(move |x| (x, y))).for_each(|(x, y)| surf.write_pixel(x, y, &px));
        Ok(())
    })
    .unwrap();
    s
}

/// Runs the filter where it is off: the reason names the bit depth and nothing in the document or its history changes.
fn assert_refused(s: &mut Session, case: &str) {
    let state = |s: &Session| (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    let before = state(s);
    assert!(!s.is_enabled(WIDE), "{case}: the menu item is greyed");
    let error = s.execute(WIDE, json!({"model": "perspective", "scale": 90})).unwrap_err();
    assert!(matches!(&error, EngineError::Disabled(_, why) if why.contains("not available in 32-bit documents")), "{case}: {error}");
    assert_eq!(state(s), before, "{case}: the document and its history stay");
}

#[test]
fn a_32_bit_rgb_document_refuses_adaptive_wide_angle_on_a_pixel_layer_and_a_smart_object() {
    let mut s = session("rgb", 32);
    assert_refused(&mut s, "pixel layer");
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert_refused(&mut s, "smart object");
}

/// The menu offers to rasterize a type layer when the reason is the layer's kind. Here that would not help.
#[test]
fn a_type_layer_in_a_32_bit_rgb_document_gets_the_same_reason() {
    let mut s = session("rgb", 32);
    s.execute("type.create", json!({"x": 10, "y": 20, "text": "Hi", "size": 12})).unwrap();
    assert_refused(&mut s, "type layer");
}

#[test]
fn a_targeted_alpha_channel_still_greys_the_filter() {
    let mut s = session("rgb", 8);
    s.execute("channel.new", json!({})).unwrap();
    assert_eq!(s.disabled_reason(WIDE).as_deref(), Some("not available while a mask or channel is targeted"));
}

#[test]
fn converting_the_document_to_16_bit_brings_adaptive_wide_angle_back() {
    let mut s = session("rgb", 32);
    assert!(!s.is_enabled(WIDE));
    s.execute("image.mode.bits16", json!({})).unwrap();
    let before = s.active().unwrap().doc.clone();
    s.execute(WIDE, json!({"model": "perspective", "scale": 90})).unwrap();
    assert_ne!(s.active().unwrap().doc, before, "the filter runs");
}

#[test]
fn other_documents_keep_adaptive_wide_angle() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("gray", 8), ("cmyk", 8), ("lab", 8), ("gray", 32)] {
        let s = session(mode, depth);
        assert_eq!(s.disabled_reason(WIDE), None, "{mode} {depth}-bit");
    }
}

#[test]
fn lens_correction_still_runs_in_a_32_bit_document() {
    let mut s = session("rgb", 32);
    let before = s.active().unwrap().doc.clone();
    s.execute(LENS, json!({"distortion": 40})).unwrap();
    assert_ne!(s.active().unwrap().doc, before);
}
