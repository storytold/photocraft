//! Edit › Fill with 50% Gray into the Quick Mask of an RGB document writes exactly half at 16 and 32 bits, not
//! 128/255; 8 bit, a Color of grey 128 and every other target keep their level (#28267).

use serde_json::{Value, json};

use crate::Session;

const LEVEL_128: f32 = 128.0 / 255.0;
const STEP_16: f32 = 1.0 / 65535.0;

/// A white document of `mode` at `depth` bits, in Quick Mask when `masked`.
fn session(mode: &str, depth: u32, masked: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    if masked {
        s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    }
    s
}

/// The Quick Mask value after one fill over the white mask.
fn masked_fill(mode: &str, depth: u32, params: Value) -> f32 {
    let mut s = session(mode, depth, true);
    s.execute("edit.fill", params).unwrap();
    s.active().unwrap().doc.quick_mask.as_ref().expect("in Quick Mask").surface.sample_channel(30, 10, 0)
}

#[test]
fn half_gray_is_exactly_half_in_deep_rgb_quick_masks() {
    // Multiply over the white mask gives the same values as Normal.
    for mode in ["normal", "multiply"] {
        for (depth, want, tolerance) in [(32, 0.5, 1e-6), (16, 0.5, STEP_16), (8, LEVEL_128, 1e-6)] {
            let got = masked_fill("rgb", depth, json!({"contents": "gray", "mode": mode}));
            assert!((got - want).abs() <= tolerance, "RGB/{depth} {mode}: {got}, reference {want}");
        }
    }
}

#[test]
fn leaving_quick_mask_selects_level_128() {
    for depth in [8, 16, 32] {
        let mut s = session("rgb", depth, true);
        s.execute("edit.fill", json!({"contents": "gray"})).unwrap();
        s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
        let selection = s.active().unwrap().doc.selection.as_ref().expect("a selection");
        assert_eq!((selection.pixel(30, 10)[0] * 255.0).round(), 128.0, "RGB/{depth}");
    }
}

#[test]
fn a_color_of_grey_128_keeps_its_level() {
    // 16 bit weighs the colour on the 0..=32768 grid, so it holds the measured 127.996/255, one step below 128/255 (#28220).
    for (depth, want) in [(8, LEVEL_128), (16, 32895.0 / 65535.0), (32, LEVEL_128)] {
        let got = masked_fill("rgb", depth, json!({"contents": "color", "color": "#808080"}));
        assert!((got - want).abs() <= 0.5 * STEP_16, "RGB/{depth}: {got}, reference {want}");
    }
}

#[test]
fn half_gray_elsewhere_keeps_level_128() {
    for mode in ["grayscale", "cmyk", "lab"] {
        let got = masked_fill(mode, 16, json!({"contents": "gray"}));
        assert!((got - LEVEL_128).abs() <= STEP_16, "{mode}/16 Quick Mask: {got}");
    }
    for depth in [16, 32] {
        let mut s = session("rgb", depth, false);
        s.execute("edit.fill", json!({"contents": "gray"})).unwrap();
        let st = s.active().unwrap();
        let got = st.doc.layers[0].surface().expect("pixels").sample_channel(30, 10, 0);
        // As the same grey picked as a Color writes it.
        let mut c = session("rgb", depth, false);
        c.execute("edit.fill", json!({"contents": "color", "color": "#808080"})).unwrap();
        let want = c.active().unwrap().doc.layers[0].surface().expect("pixels").sample_channel(30, 10, 0);
        assert_eq!(got, want, "RGB/{depth} layer");
    }
}
