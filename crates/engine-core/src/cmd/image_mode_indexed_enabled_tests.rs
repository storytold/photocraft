//! Image > Mode > Indexed Color is greyed in RGB 16 bit, CMYK and Lab, and stays enabled in RGB 8, Grayscale 8 and
//! Duotone 8 (#30414).

use super::*;

const CMD: &str = "image.mode.indexedColor";

fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

#[test]
fn rgb_16_cmyk_and_lab_grey_indexed_color_and_refuse_it_without_a_history_step() {
    for (mode, depth) in [("rgb", 16), ("cmyk", 8), ("cmyk", 16), ("lab", 8), ("lab", 16)] {
        let mut s = session(mode, depth);
        let past = s.active().unwrap().history.past_len();
        assert!(!s.is_enabled(CMD), "{mode} {depth}: greyed");
        let e = s.execute(CMD, json!({"palette": "web", "forced": "none", "dither": "none"})).unwrap_err();
        assert!(matches!(e, EngineError::Disabled(..)), "{mode} {depth}: {e}");
        let st = s.active().unwrap();
        assert_eq!(st.history.past_len(), past, "{mode} {depth}: no history step");
        assert_ne!(st.doc.mode, ColorMode::Indexed, "{mode} {depth}: mode unchanged");
    }
}

#[test]
fn rgb_8_and_gray_8_keep_indexed_color() {
    for mode in ["rgb", "gray"] {
        let mut s = session(mode, 8);
        assert!(s.is_enabled(CMD), "{mode}");
        s.execute(CMD, json!({"palette": "web", "forced": "none", "dither": "none"})).unwrap();
        assert_eq!(s.active().unwrap().doc.mode, ColorMode::Indexed, "{mode}");
    }
}

#[test]
fn duotone_8_and_an_indexed_document_keep_indexed_color() {
    let mut s = session("gray", 8);
    s.execute("image.mode.duotone", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Duotone);
    assert!(s.is_enabled(CMD), "duotone");
    let mut s = session("rgb", 8);
    s.execute(CMD, json!({"palette": "web", "forced": "none", "dither": "none"})).unwrap();
    assert!(s.is_enabled(CMD), "indexed");
}
