//! Image › Auto Color is an RGB command: every other colour mode greys it (#30440).
use super::*;

/// A document with a gradient-free grey fill, converted by `modes` in order.
fn document(modes: &[&str]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    for mode in modes {
        s.execute(mode, json!({})).unwrap_or_else(|e| panic!("{mode}: {e}"));
    }
    s
}

#[test]
fn only_rgb_documents_offer_auto_color() {
    for modes in [&["image.mode.cmyk"][..], &["image.mode.lab"], &["image.mode.grayscale"], &["image.mode.indexedColor"], &["image.mode.multichannel"]] {
        let mut s = document(modes);
        let (before, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        assert!(!s.is_enabled("image.autoColor"), "{modes:?}");
        assert!(s.execute("image.autoColor", json!({})).is_err(), "{modes:?}");
        assert_eq!(s.active().unwrap().doc, before, "{modes:?}");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{modes:?}");
    }
    // Auto Tone and Auto Contrast are not tied to RGB.
    for modes in [&["image.mode.cmyk"][..], &["image.mode.lab"], &["image.mode.grayscale"]] {
        let s = document(modes);
        assert!(s.is_enabled("image.autoTone") && s.is_enabled("image.autoContrast"), "{modes:?}");
    }
    for modes in [&[][..], &["image.mode.bits16"], &["image.mode.bits32"]] {
        assert!(document(modes).is_enabled("image.autoColor"), "{modes:?}");
    }
}
