//! #25661: Layer > New Adjustment Layer > Hue/Saturation is unavailable in Grayscale, Bitmap,
//! Indexed and Multichannel documents (the entry greyed with a reason, the command refused, no
//! layer and no history state) and keeps working in RGB, CMYK and Lab documents. 32-bit Grayscale
//! is not measured and keeps today's behaviour, as Image > Adjustments > Hue/Saturation does (#14749).

use super::*;
use photocraft_color::ColorMode;
use photocraft_doc::{Color, Document, SampleType, Size};

const HS_LAYER: &str = "layer.newAdjustmentLayer.hueSaturation";

fn session(mode: ColorMode, depth: SampleType) -> Session {
    let d = Document::with_background("hs", Size::new(16, 16), mode, depth, Color::WHITE);
    let mut s = crate::session();
    s.add_document(d, None);
    s
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn refused_modes_add_no_layer_and_no_history_state() {
    let cases = [
        (ColorMode::Grayscale, SampleType::U8),
        (ColorMode::Grayscale, SampleType::U16),
        (ColorMode::Bitmap, SampleType::U8),
        (ColorMode::Indexed, SampleType::U8),
        (ColorMode::Multichannel, SampleType::U8),
    ];
    for (mode, depth) in cases {
        let mut s = session(mode, depth);
        let before = steps(&s);
        assert!(!s.is_enabled(HS_LAYER), "{mode:?}: the entry is greyed");
        match s.execute(HS_LAYER, json!({})) {
            Err(EngineError::Disabled(_, why)) => assert!(why.contains("not available"), "{mode:?}: reason was {why}"),
            other => panic!("{mode:?}: expected a refusal, got {other:?}"),
        }
        assert_eq!(steps(&s), before, "{mode:?}: the refusal added a history state");
    }
}

#[test]
fn other_modes_still_make_the_layer() {
    let cases = [
        (ColorMode::Rgb, SampleType::U8),
        (ColorMode::Rgb, SampleType::U16),
        (ColorMode::Rgb, SampleType::F32),
        (ColorMode::Cmyk, SampleType::U8),
        (ColorMode::Lab, SampleType::U8),
        // Not measured: 32-bit Grayscale keeps today's behaviour.
        (ColorMode::Grayscale, SampleType::F32),
    ];
    for (mode, depth) in cases {
        let mut s = session(mode, depth);
        let before = steps(&s);
        assert!(s.is_enabled(HS_LAYER), "{mode:?}: the entry is enabled");
        s.execute(HS_LAYER, json!({})).unwrap();
        assert_eq!(steps(&s), before + 1, "{mode:?}: one history state");
    }
}
