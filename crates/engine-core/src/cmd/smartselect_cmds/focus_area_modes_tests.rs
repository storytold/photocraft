//! #27013: Focus Area is greyed in Indexed Color and Bitmap documents, and running it there changes nothing.

use photocraft_color::{ColorMode, SampleType};

use super::object_mode_refusal_tests::{selection, session, steps};
use super::*;

const FOCUS: &str = "select.focusArea";

fn assert_refused(s: &mut Session, mode_name: &str) {
    let reason = s.disabled_reason(FOCUS).expect("greyed");
    assert!(reason.contains(mode_name), "the reason names {mode_name}: {reason}");
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    let (before, n) = (selection(s), steps(s));
    let err = s.execute(FOCUS, json!({})).unwrap_err();
    assert_eq!(err, EngineError::Disabled(FOCUS.into(), reason));
    assert_eq!(selection(s), before, "{mode_name}: selection unchanged");
    assert_eq!(steps(s), n, "{mode_name}: no history");
}

#[test]
fn indexed_document_refuses_until_converted_to_rgb() {
    let mut s = session(ColorMode::Rgb, SampleType::U8);
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    assert_refused(&mut s, "Indexed Color");
    s.execute("image.mode.rgb", json!({})).unwrap();
    assert_eq!(s.disabled_reason(FOCUS), None);
}

#[test]
fn bitmap_document_refuses_until_converted_to_grayscale() {
    let mut s = session(ColorMode::Grayscale, SampleType::U8);
    s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    assert_refused(&mut s, "Bitmap");
    s.execute("image.mode.grayscale", json!({})).unwrap();
    assert_eq!(s.disabled_reason(FOCUS), None);
}

#[test]
fn other_modes_keep_running_and_no_document_stays_greyed() {
    assert!(crate::session().disabled_reason(FOCUS).is_some(), "greyed with no document");
    let measured = [
        (ColorMode::Rgb, SampleType::U8),
        (ColorMode::Rgb, SampleType::U16),
        (ColorMode::Rgb, SampleType::F32),
        (ColorMode::Cmyk, SampleType::U8),
        (ColorMode::Lab, SampleType::U8),
        (ColorMode::Grayscale, SampleType::U8),
    ];
    // Not measured in the reference: they keep today's behaviour.
    let unmeasured = [(ColorMode::Multichannel, SampleType::U8), (ColorMode::Duotone, SampleType::U8)];
    for (mode, depth) in measured.into_iter().chain(unmeasured) {
        let mut s = session(mode, depth);
        assert_eq!(s.disabled_reason(FOCUS), None, "{mode:?}/{depth:?}");
        s.execute(FOCUS, json!({})).unwrap_or_else(|e| panic!("{mode:?}/{depth:?}: {e}"));
        assert!(selection(&s).is_some(), "{mode:?}/{depth:?}: selected");
    }
}
