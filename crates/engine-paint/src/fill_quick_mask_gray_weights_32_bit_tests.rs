//! Edit › Fill with a colour into the Quick Mask of an RGB 32-bit document writes
//! 0.30 R + 0.59 G + 0.11 B of the colour's sRGB numbers, unrounded, the weights 8 and 16 bit use
//! (#28216).

use crate::Session;
use serde_json::json;

/// A 32-bit RGB document in Quick Mask.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 32, "mode": "rgb", "depth": 32, "background": "white"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s
}

fn quick_mask_value(s: &Session) -> f32 {
    let q = s.active().unwrap().doc.quick_mask.as_ref().expect("in Quick Mask");
    q.surface.pixel(10, 10)[0]
}

fn weighted(rgb: [u8; 3]) -> f32 {
    let [r, g, b] = rgb.map(f32::from);
    (0.30 * r + 0.59 * g + 0.11 * b) / 255.0
}

#[test]
fn colour_fill_takes_the_weighted_grey_unrounded() {
    for rgb in [[200, 30, 30], [30, 30, 200], [0, 255, 0], [255, 0, 0], [0, 0, 255], [255, 255, 0], [30, 200, 120]] {
        let mut s = session();
        let hex = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
        s.execute("edit.fill", json!({"contents": "color", "color": hex})).unwrap();
        let (got, want) = (quick_mask_value(&s), weighted(rgb));
        assert!((got - want).abs() < 0.00001, "{hex}: got {got}, want {want}");
    }
}

#[test]
fn foreground_and_background_fills_take_the_same_grey() {
    for contents in ["foreground", "background"] {
        let mut s = session();
        s.tools.foreground = [0.0, 1.0, 0.0, 1.0];
        s.tools.background = [0.0, 1.0, 0.0, 1.0];
        s.execute("edit.fill", json!({"contents": contents})).unwrap();
        let (got, want) = (quick_mask_value(&s), weighted([0, 255, 0]));
        assert!((got - want).abs() < 0.00001, "{contents}: got {got}, want {want}");
    }
}

#[test]
fn leaving_quick_mask_after_a_red_fill_selects_level_77() {
    let mut s = session();
    s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    let selection = s.active().unwrap().doc.selection.as_ref().expect("a selection");
    assert_eq!((selection.pixel(10, 10)[0] * 255.0).round(), 77.0);
}

#[test]
fn greys_and_colours_above_one_keep_the_channel_conversion() {
    for c in [[0.0, 0.0, 0.0, 1.0], [0.5, 0.5, 0.5, 1.0], [1.0, 1.0, 1.0, 1.0], [2.0, 0.0, 0.0, 1.0]] {
        assert_eq!(super::rgb_quick_mask_gray(super::SampleType::F32, c), None, "{c:?}");
    }
}
