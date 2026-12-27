//! #18673: in an 8- or 16-bit Grayscale document a gradient on a layer mask stores its colours through the document's
//! gray in Gradient mode too (RGB 128 → 105, red → 107; 16 bit 27112 and 27588 of 65535), the values a Classic draw
//! stores (spec `tool-gradient-mask-pixel-values-w2.md` §4.1, §4.4). Gradient mode in an RGB document keeps luma.

use serde_json::{Value, json};

fn mask_doc(mode: &str, depth: u8) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 20, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s
}

/// The mask level at the middle of a flat `hex` → `hex` draw (100,10) → (700,10), dither off, in the document's
/// depth units (0..255 or 0..65535).
fn flat(mode: &str, depth: u8, hex: &str, extra: Value) -> f32 {
    flat_in(&mut mask_doc(mode, depth), depth, hex, extra)
}

fn flat_in(s: &mut crate::Session, depth: u8, hex: &str, extra: Value) -> f32 {
    let mut p = json!({"from": [100, 10], "to": [700, 10], "dither": false, "target": "mask", "stops": [[0, hex], [1, hex]]});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    s.execute("paint.gradient", p.clone()).unwrap();
    let st = s.active().unwrap();
    let surface = crate::channel_cmds::read_target_surface(&st.doc, st.active_layer, &p).unwrap();
    let scale = if depth == 16 { 65535.0 } else { 255.0 };
    surface.pixel(400, 10)[0] * scale
}

/// Measured flat stops: (colour, 8-bit level, 16-bit value).
const GRAY_DOC: [(&str, f32, f32); 2] = [("#808080", 105.5, 27112.0), ("#ff0000", 107.3, 27588.0)];

#[test]
fn gradient_mode_in_a_grayscale_document_converts_through_its_gray() {
    for method in [json!("smooth"), json!("classic"), Value::Null] {
        for (hex, level8, level16) in GRAY_DOC {
            let got = flat("grayscale", 8, hex, json!({"method": method, "classic": false}));
            assert!((got - level8).abs() <= 1.0, "{hex} Gray 8, {method}: {got:.1}, measured {level8}");
            let got = flat("grayscale", 16, hex, json!({"method": method, "classic": false}));
            assert!((got - level16).abs() <= 260.0, "{hex} Gray 16, {method}: {got:.0}, measured {level16}");
        }
    }
}

#[test]
fn gradient_mode_stores_what_classic_stores_in_a_grayscale_document() {
    for depth in [8, 16] {
        for (hex, _, _) in GRAY_DOC {
            let gradient = flat("grayscale", depth, hex, json!({"method": "smooth", "classic": false}));
            let classic = flat("grayscale", depth, hex, json!({"method": "smooth", "classic": true}));
            let tolerance = if depth == 16 { 260.0 } else { 1.0 };
            assert!((gradient - classic).abs() <= tolerance, "{hex} Gray {depth}: Gradient mode {gradient:.1}, Classic {classic:.1}");
        }
    }
}

#[test]
fn gradient_mode_in_an_rgb_document_keeps_luma() {
    // (colour, luma 8 bit): grey unchanged, red as Rec. 601 luma.
    for (hex, luma) in [("#808080", 128.0), ("#ff0000", 76.2)] {
        let got = flat("rgb", 8, hex, json!({"method": "classic", "classic": false}));
        assert!((got - luma).abs() <= 1.0, "{hex} RGB 8: {got:.1}, luma {luma}");
        let got = flat("rgb", 16, hex, json!({"method": "classic", "classic": false}));
        assert!((got - luma * 257.0).abs() <= 260.0, "{hex} RGB 16: {got:.0}, luma {}", luma * 257.0);
    }
}

/// A new document captures the working gray. Only a matching space takes the measured conversion path.
#[test]
fn tagged_gray_mask_keeps_luma_when_the_working_space_changes() {
    let mut s = mask_doc("grayscale", 8);
    let draw = |s: &mut crate::Session| flat_in(s, 8, "#ff0000", json!({"method": "smooth", "classic": false}));
    let matching = draw(&mut s);
    assert!((matching - 107.3).abs() <= 1.0, "red through the embedded working gray: {matching}");
    s.execute("edit.colorSettings", json!({"workingGray": "gray-gamma-2.2"})).unwrap();
    let different = draw(&mut s);
    assert!((different - 76.2).abs() <= 1.0, "red luma with a different working gray: {different}");
}
