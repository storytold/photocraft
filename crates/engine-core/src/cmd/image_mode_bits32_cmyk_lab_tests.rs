//! Image > Mode > 32 Bits/Channel is greyed and refused in CMYK and Lab documents, 8 and 16 bit (#25415).

use super::*;

fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

#[test]
fn cmyk_and_lab_grey_32_bits_and_refuse_it_without_a_history_step() {
    for mode in ["cmyk", "lab"] {
        for depth in [8, 16] {
            let mut s = session(mode, depth);
            let past = s.active().unwrap().history.past_len();
            assert!(!s.is_enabled("image.mode.bits32"), "{mode} {depth}: greyed");
            let e = s.execute("image.mode.bits32", json!({})).unwrap_err();
            assert!(matches!(e, EngineError::Disabled(..)), "{mode} {depth}: {e}");
            let st = s.active().unwrap();
            assert_eq!(st.history.past_len(), past, "{mode} {depth}: no history step");
            assert_eq!(st.doc.depth, if depth == 8 { SampleType::U8 } else { SampleType::U16 }, "{mode} {depth}: depth unchanged");
        }
    }
}

#[test]
fn cmyk_and_lab_keep_8_and_16_bits_enabled() {
    for mode in ["cmyk", "lab"] {
        for depth in [8, 16] {
            let s = session(mode, depth);
            assert!(s.is_enabled("image.mode.bits8"), "{mode} {depth}: 8");
            assert!(s.is_enabled("image.mode.bits16"), "{mode} {depth}: 16");
        }
    }
}

#[test]
fn rgb_and_gray_keep_32_bits() {
    for mode in ["rgb", "gray"] {
        let mut s = session(mode, 8);
        assert!(s.is_enabled("image.mode.bits32"), "{mode}");
        s.execute("image.mode.bits32", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.depth, SampleType::F32, "{mode}");
    }
}

#[test]
fn cmyk_and_lab_already_at_32_bit_keep_the_same_depth_no_op() {
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        let mut s = session("rgb", 8);
        {
            let st = s.active_mut().unwrap();
            let doc = std::sync::Arc::make_mut(st.doc_mut());
            doc.mode = mode;
            doc.depth = SampleType::F32;
        }
        let past = s.active().unwrap().history.past_len();
        assert!(s.is_enabled("image.mode.bits32"), "{mode:?}: enabled");
        s.execute("image.mode.bits32", json!({})).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.history.past_len(), past, "{mode:?}: no history step");
        assert_eq!(st.doc.depth, SampleType::F32, "{mode:?}: depth unchanged");
    }
}
