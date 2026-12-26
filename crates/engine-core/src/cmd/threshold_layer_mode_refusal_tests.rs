//! #26656: Layer > New Adjustment Layer > Threshold is refused in RGB 32-bit, Bitmap, Indexed
//! Color and Multichannel documents and keeps working in the other modes.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, Size};
use serde_json::json;

const THRESHOLD: &str = "layer.newAdjustmentLayer.threshold";

fn session(mode: ColorMode, depth: SampleType) -> crate::Session {
    let mut session = crate::session();
    let doc = Document::with_background("Threshold mode", Size::new(16, 16), mode, depth, Color::rgb(1.0, 1.0, 1.0));
    session.add_document(doc, None);
    session
}

#[test]
fn refused_modes_grey_the_command_and_change_nothing() {
    use ColorMode::{Bitmap, Indexed, Multichannel, Rgb};
    use SampleType::{F32, U8};
    const NOT_AVAILABLE: &str = "The command \"Make\" is not currently available.";
    const NOT_SUPPORTED: &str = "Could not complete the command because that content type is not supported for this color mode.";
    for (mode, depth, reason) in [(Rgb, F32, NOT_SUPPORTED), (Bitmap, U8, NOT_AVAILABLE), (Indexed, U8, NOT_AVAILABLE), (Multichannel, U8, NOT_AVAILABLE)] {
        let mut s = session(mode, depth);
        let before = s.active().unwrap();
        let snapshot = (before.doc.layers.len(), before.active_layer, before.history.past_len(), before.is_dirty());
        assert!(!s.is_enabled(THRESHOLD), "{mode:?}/{depth:?}");
        assert_eq!(s.disabled_reason(THRESHOLD).as_deref(), Some(reason), "{mode:?}/{depth:?}");
        match s.execute(THRESHOLD, json!({})) {
            Err(crate::EngineError::Disabled(id, why)) => assert_eq!((id.as_str(), why.as_str()), (THRESHOLD, reason), "{mode:?}/{depth:?}"),
            other => panic!("{mode:?}/{depth:?}: expected the refusal, got {other:?}"),
        }
        let after = s.active().unwrap();
        assert_eq!((after.doc.layers.len(), after.active_layer, after.history.past_len(), after.is_dirty()), snapshot, "{mode:?}/{depth:?}");
    }
}

#[test]
fn supported_modes_still_make_the_layer() {
    use ColorMode::{Cmyk, Grayscale, Lab, Rgb};
    use SampleType::{U8, U16};
    for mode in [Rgb, Grayscale, Cmyk, Lab] {
        for depth in [U8, U16] {
            let mut s = session(mode, depth);
            let layers = s.active().unwrap().doc.layers.len();
            assert!(s.is_enabled(THRESHOLD), "{mode:?}/{depth:?}");
            s.execute(THRESHOLD, json!({})).unwrap_or_else(|e| panic!("{mode:?}/{depth:?}: {e}"));
            assert!(s.active().unwrap().doc.layers.len() > layers, "{mode:?}/{depth:?}");
        }
    }
}
