//! Edit › Fill with Subtract in the Quick Mask of an RGB 32-bit document writes the plain difference, also below zero,
//! as the reference application does: 0.5 minus (191,191,191) gives -0.249020 (#28221). Other depths and targets stop at 0.

use crate::Session;
use serde_json::{Value, json};

const SOURCE: f32 = 191.0 / 255.0;

fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

fn color(v: f32, mode: &str) -> Value {
    json!({"contents": "color", "color": [v, v, v, 1.0], "mode": mode})
}

/// A Quick Mask of `value` after a Subtract fill of (191,191,191).
fn quick_mask(mode: &str, depth: u32, value: f32) -> (Session, f32) {
    let mut s = session(mode, depth);
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("edit.fill", color(value, "normal")).unwrap();
    s.execute("edit.fill", color(SOURCE, "subtract")).unwrap();
    let got = s.active().unwrap().doc.quick_mask.as_ref().unwrap().surface.sample_channel(8, 8, 0);
    (s, got)
}

#[test]
fn rgb_32_bit_writes_the_plain_difference() {
    for (value, want) in [(0.5, -0.249_020), (0.0, -0.749_020), (1.0, 0.250_980)] {
        let (_, got) = quick_mask("rgb", 32, value);
        assert!((got - want).abs() < 1e-5, "{value}: {got}, reference {want}");
    }
}

#[test]
fn leaving_quick_mask_with_values_below_zero_gives_a_valid_selection() {
    let mut s = session("rgb", 32);
    // The mask is 1 on the selected right half and 0 on the left, so the left goes below zero.
    s.execute("select.rect", json!({"x": 8, "y": 0, "width": 8, "height": 16})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("edit.fill", color(SOURCE, "subtract")).unwrap();
    let left = s.active().unwrap().doc.quick_mask.as_ref().unwrap().surface.sample_channel(4, 8, 0);
    assert!(left < -0.7, "{left}");
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    let sel = s.active().unwrap().doc.selection.as_ref().expect("the right half stays selected");
    assert_eq!(sel.sample_channel(4, 8, 0), 0.0, "below zero selects nothing");
    let right = sel.sample_channel(12, 8, 0);
    assert!((right - (1.0 - SOURCE)).abs() < 1.0 / 255.0, "{right}");
}

#[test]
fn leaving_a_mask_wholly_below_zero_says_no_pixels_are_selected() {
    let mut s = session("rgb", 32);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 16})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("edit.fill", color(0.5, "normal")).unwrap();
    s.execute("edit.fill", color(SOURCE, "subtract")).unwrap();
    let reply = s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(reply["noPixels"], json!(true), "{reply}");
    assert!(s.active().unwrap().doc.selection.is_none());
}

#[test]
fn switching_an_empty_mask_below_zero_to_masked_areas_makes_it_colourless() {
    let mut s = session("rgb", 32);
    let options = |s: &mut Session, indicates: &str| s.execute("channel.options", json!({"channel": "quickMask", "indicates": indicates})).unwrap();
    let value = |s: &Session| s.active().unwrap().doc.quick_mask.as_ref().unwrap().surface.sample_channel(8, 8, 0);
    options(&mut s, "selected");
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("edit.fill", color(1.0, "subtract")).unwrap();
    assert!(value(&s) < 0.0, "{}", value(&s));
    options(&mut s, "masked");
    assert_eq!(value(&s), 1.0);
}

#[test]
fn integer_depths_and_grayscale_stop_at_zero() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("grayscale", 32)] {
        assert_eq!(quick_mask(mode, depth, 0.5).1, 0.0, "{mode}/{depth}");
    }
}

#[test]
fn a_32_bit_alpha_channel_and_a_pixel_layer_stop_at_zero() {
    let mut s = session("rgb", 32);
    s.execute("edit.fill", color(0.5, "normal")).unwrap();
    s.execute("edit.fill", color(SOURCE, "subtract")).unwrap();
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().sample_channel(8, 8, 0);
    assert_eq!(layer, 0.0, "pixel layer");

    s.execute("channel.new", json!({"fill": "white"})).unwrap();
    s.execute("edit.fill", color(0.5, "normal")).unwrap();
    s.execute("edit.fill", color(SOURCE, "subtract")).unwrap();
    assert_eq!(s.active().unwrap().doc.channels[0].surface.sample_channel(8, 8, 0), 0.0, "alpha channel");
}
