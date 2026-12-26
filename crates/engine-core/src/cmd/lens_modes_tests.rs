//! Lens Correction is greyed and refused in 32-bit RGB, CMYK, Lab and Multichannel documents (#30206). RGB 8- and
//! 16-bit and Grayscale 8- and 16-bit keep it. 32-bit Grayscale and Duotone were not measured and keep today's
//! behaviour. Adaptive Wide Angle is not changed here.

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

fn multichannel() -> Session {
    let mut s = session("rgb", 8);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s
}

fn state(s: &Session) -> (std::sync::Arc<photocraft_doc::Document>, usize) {
    (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len())
}

/// Runs the filter where it is off: the reason names the mode or depth, and the document and history stay.
fn assert_refused(s: &mut Session, case: &str, word: &str) {
    let before = state(s);
    assert!(!s.is_enabled(LENS), "{case}: the menu item is greyed");
    let error = s.execute(LENS, json!({"distortion": 40})).unwrap_err();
    assert!(matches!(&error, EngineError::Disabled(_, why) if why.contains(word)), "{case}: {error}");
    assert_eq!(state(s), before, "{case}: the document and its history stay");
}

#[test]
fn refused_modes_are_greyed_and_refused_with_a_reason() {
    assert_refused(&mut session("rgb", 32), "RGB 32-bit", "32-bit");
    assert_refused(&mut session("cmyk", 8), "CMYK 8-bit", "CMYK");
    assert_refused(&mut session("lab", 8), "Lab 8-bit", "Lab");
    assert_refused(&mut multichannel(), "Multichannel", "Multichannel");
}

#[test]
fn deeper_cmyk_and_lab_documents_are_refused_too() {
    assert_refused(&mut session("cmyk", 16), "CMYK 16-bit", "CMYK");
    assert_refused(&mut session("lab", 16), "Lab 16-bit", "Lab");
}

/// The menu offers to rasterize a type layer when the reason is the layer's kind. Here that would not help.
#[test]
fn a_type_layer_in_a_refused_mode_gets_the_mode_reason() {
    for (case, mut s, word) in [("RGB 32-bit", session("rgb", 32), "32-bit"), ("CMYK 8-bit", session("cmyk", 8), "CMYK")] {
        s.execute("type.create", json!({"x": 10, "y": 20, "text": "Hi", "size": 12})).unwrap();
        assert_refused(&mut s, case, word);
    }
}

#[test]
fn measured_live_documents_keep_lens_correction_and_it_runs() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("gray", 8), ("gray", 16)] {
        let mut s = session(mode, depth);
        assert_eq!(s.disabled_reason(LENS), None, "{mode} {depth}-bit");
        let before = s.active().unwrap().doc.clone();
        s.execute(LENS, json!({"distortion": 40})).unwrap_or_else(|e| panic!("{mode} {depth}-bit: {e}"));
        assert_ne!(s.active().unwrap().doc, before, "{mode} {depth}-bit: the filter runs");
    }
}

/// Not measured in the reference application: today's behaviour is kept.
#[test]
fn unmeasured_documents_keep_their_behaviour() {
    assert_eq!(session("gray", 32).disabled_reason(LENS), None, "Grayscale 32-bit");
    let mut s = session("rgb", 8);
    s.execute("image.mode.grayscale", json!({})).unwrap();
    s.execute("image.mode.duotone", json!({})).unwrap();
    assert_eq!(s.disabled_reason(LENS), None, "Duotone");
}

#[test]
fn a_targeted_alpha_channel_still_greys_the_filter() {
    let mut s = session("rgb", 8);
    s.execute("channel.new", json!({})).unwrap();
    assert_eq!(s.disabled_reason(LENS).as_deref(), Some("not available while a mask or channel is targeted"));
}

#[test]
fn converting_a_32_bit_document_to_16_bit_brings_lens_correction_back() {
    let mut s = session("rgb", 32);
    assert!(!s.is_enabled(LENS));
    s.execute("image.mode.bits16", json!({})).unwrap();
    assert!(s.is_enabled(LENS));
}

#[test]
fn adaptive_wide_angle_is_not_changed() {
    for (case, s) in
        [("CMYK 8-bit", session("cmyk", 8)), ("Lab 8-bit", session("lab", 8)), ("Multichannel", multichannel()), ("Gray 32-bit", session("gray", 32))]
    {
        assert_eq!(s.disabled_reason(WIDE), None, "{case}");
    }
    assert_eq!(session("rgb", 32).disabled_reason(WIDE).as_deref(), Some("not available in 32-bit documents"));
    assert_eq!(session("rgb", 8).disabled_reason(WIDE), None);
}
