//! Image > Mode > 16 and 32 Bits/Channel are greyed for an Indexed Color document (#25357).

use super::*;

const DEPTHS: [&str; 2] = ["image.mode.bits16", "image.mode.bits32"];

fn session(mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": 8, "background": "white"})).unwrap();
    s
}

#[test]
fn indexed_greys_16_and_32_bits_and_refuses_them() {
    let mut s = session("rgb");
    s.execute("image.mode.indexedColor", json!({"palette": "web", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Indexed);
    for cmd in DEPTHS {
        assert!(!s.is_enabled(cmd), "{cmd} is greyed");
        let e = s.execute(cmd, json!({})).unwrap_err();
        assert!(matches!(e, EngineError::Disabled(..)), "{cmd}: {e}");
        assert_eq!(s.active().unwrap().doc.depth, SampleType::U8, "{cmd}: depth unchanged");
    }
    assert!(s.is_enabled("image.mode.bits8"), "8 Bits/Channel stays enabled");
}

#[test]
fn other_modes_keep_16_and_32_bits_enabled() {
    for mode in ["rgb", "gray"] {
        let s = session(mode);
        for cmd in DEPTHS {
            assert!(s.is_enabled(cmd), "{mode}: {cmd}");
        }
    }
    // CMYK and Lab keep 16 Bits/Channel; their 32 Bits/Channel is greyed (#25415).
    for mode in ["cmyk", "lab"] {
        assert!(session(mode).is_enabled("image.mode.bits16"), "{mode}: image.mode.bits16");
    }
    let mut s = session("rgb");
    s.execute("image.mode.multichannel", json!({})).unwrap();
    // Multichannel keeps 16 Bits/Channel; its 32 Bits/Channel is greyed (#30417).
    assert!(s.is_enabled("image.mode.bits16"));
    assert!(!s.is_enabled("image.mode.bits32"));
}
