use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, Size};
use serde_json::json;

fn session(mode: ColorMode, depth: SampleType) -> crate::Session {
    let mut session = crate::session();
    let doc = Document::with_background("Invert mode", Size::new(64, 64), mode, depth, Color::rgb(1.0, 1.0, 1.0));
    session.add_document(doc, None);
    session
}

#[test]
fn invert_layer_refuses_unsupported_modes_without_mutation() {
    use ColorMode::{Bitmap, Indexed, Multichannel, Rgb};
    use SampleType::{F32, U8};
    let id = "layer.newAdjustmentLayer.invert";
    for (mode, depth) in [(Rgb, F32), (Bitmap, U8), (Indexed, U8), (Multichannel, U8)] {
        let mut s = session(mode, depth);
        let before = s.active().unwrap();
        let snapshot = (before.doc.layers.len(), before.active_layer, before.history.past_len(), before.is_dirty());
        assert!(!s.is_enabled(id), "{mode:?}/{depth:?}");
        assert!(s.execute(id, json!({})).is_err());
        let after = s.active().unwrap();
        assert_eq!((after.doc.layers.len(), after.active_layer, after.history.past_len(), after.is_dirty()), snapshot);
    }
}

#[test]
fn invert_layer_keeps_supported_modes_and_other_adjustments() {
    use ColorMode::{Cmyk, Grayscale, Lab, Rgb};
    use SampleType::{U8, U16};
    let id = "layer.newAdjustmentLayer.invert";
    for mode in [Rgb, Grayscale, Cmyk, Lab] {
        for depth in [U8, U16] {
            let mut s = session(mode, depth);
            assert!(s.is_enabled(id), "{mode:?}/{depth:?}");
            s.execute(id, json!({})).unwrap_or_else(|e| panic!("{mode:?}/{depth:?}: {e}"));
        }
    }
    let mut s = session(Rgb, SampleType::F32);
    assert!(s.is_enabled("layer.newAdjustmentLayer.posterize"));
}
