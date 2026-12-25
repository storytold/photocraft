//! #28564, #32735: Multiply on CMYK and Lab channels and on their composite blends the stored values.

use photocraft_doc::Document;
use serde_json::{Value, json};

use super::LiveStroke;
use crate::Session;

const TOP: [u8; 3] = [200, 100, 50];
const RED: [u8; 3] = [220, 30, 30];
const BLUE: [u8; 3] = [30, 120, 200];

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn session(mode: &str, depth: u32, fill: [u8; 3], color: [u8; 3], targets: &[usize]) -> (Session, Value) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": hex(fill)})).unwrap();
    s.execute("tools.setColors", json!({"foreground": hex(color)})).unwrap();
    let mut params = json!({"points": [[12, 12]], "size": 5});
    if !targets.is_empty() {
        params["target"] = json!({"colors": targets});
    }
    (s, params)
}

/// The stored samples in the middle of the dab, 0..=1 (CMYK as amounts of ink).
fn stored(s: &Session, doc: &Document) -> Vec<f32> {
    let layer = s.active().unwrap().active_layer.unwrap();
    doc.layer(layer).unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(12, 12, 13, 13))
}

/// The stored samples before and after `clicks` Pencil clicks in Multiply.
fn multiply(mode: &str, depth: u32, fill: [u8; 3], color: [u8; 3], targets: &[usize], clicks: usize) -> (Vec<f32>, Vec<f32>) {
    let (mut s, mut params) = session(mode, depth, fill, color, targets);
    params["mode"] = json!("multiply");
    let before = stored(&s, &s.active().unwrap().doc);
    for _ in 0..clicks {
        let live = LiveStroke::begin_with(&s, "paint.pencil", &params).unwrap();
        let preview = stored(&s, &live.doc);
        s.execute("paint.pencil", params.clone()).unwrap();
        assert_eq!(preview, stored(&s, &s.active().unwrap().doc), "live and committed pixels");
    }
    let after = stored(&s, &s.active().unwrap().doc);
    (before, after)
}

fn assert_near(got: &[f32], want: &[f32], full: f32, tolerance: f32, what: &str) {
    for (g, w) in got.iter().zip(want) {
        assert!((g * full - w).abs() <= tolerance, "{what}: want {want:?}, got {:?}", got.iter().map(|v| v * full).collect::<Vec<_>>());
    }
}

/// The expected levels are measured in the reference application, on both sides of the neutral middle.
#[test]
fn lab_channels_multiply_in_their_own_values() {
    let (before, after) = multiply("lab", 8, TOP, RED, &[1, 2], 2);
    assert_near(&after[1..3], &[237.0, 227.0], 255.0, 2.0, "8 bit");
    assert_eq!((before[0], before[3]), (after[0], after[3]), "Lightness and transparency stay");
    let (_, after) = multiply("lab", 16, TOP, RED, &[1, 2], 2);
    assert_near(&after[1..3], &[60679.0, 58213.0], 65535.0, 300.0, "16 bit");
    let (_, after) = multiply("lab", 8, BLUE, RED, &[1, 2], 1);
    assert_near(&after[1..3], &[192.0, 110.0], 255.0, 2.0, "below the middle");
    let (_, after) = multiply("lab", 8, TOP, RED, &[0, 1], 1);
    assert_near(&after[..2], &[67.0, 215.0], 255.0, 2.0, "Lightness and a");
}

/// 1 = no ink: each click multiplies by the value a Normal click stores, on several channels, on one (its grey
/// level) and on the composite (#32735).
#[test]
fn cmyk_channels_multiply_by_ink() {
    for (depth, full) in [(8, 255.0), (16, 65535.0)] {
        for targets in [&[0, 1][..], &[0], &[]] {
            let (mut s, params) = session("cmyk", depth, TOP, RED, targets);
            s.execute("paint.pencil", params).unwrap();
            let color = stored(&s, &s.active().unwrap().doc);
            let (before, after) = multiply("cmyk", depth, TOP, RED, targets, 2);
            for i in 0..4 {
                let painted = targets.is_empty() || targets.contains(&i);
                let want = if painted { 1.0 - (1.0 - before[i]) * (1.0 - color[i]).powi(2) } else { before[i] };
                let tolerance = if painted { full / 255.0 } else { 0.0 };
                assert_near(&after[i..=i], &[want * full], full, tolerance, &format!("{depth} bit, target {targets:?}, ink {i}"));
            }
        }
    }
}

/// #32735: one targeted channel is multiplied by the colour's grey level, `a` and `b` without a neutral middle.
#[test]
fn one_lab_channel_is_a_plain_product_with_the_level() {
    for (depth, full, tolerance, want) in [(8, 255.0, 2.0, [47.0, 57.0, 59.0]), (16, 65535.0, 20.0, [12124.0, 14516.0, 15220.0])] {
        for (channel, want) in want.into_iter().enumerate() {
            let (mut before, after) = multiply("lab", depth, TOP, RED, &[channel], 1);
            // 16-bit `a` and `b` count 256 steps per unit from -128: their full scale is 65280.
            let full = if depth == 16 && channel > 0 { 65280.0 } else { full };
            assert_near(&after[channel..=channel], &[want], full, tolerance, &format!("{depth} bit, channel {channel}"));
            before[channel] = after[channel];
            assert_eq!(before, after, "the other channels stay");
        }
    }
}

/// #32735: the whole Lab image follows the rule of several targeted channels.
#[test]
fn the_lab_composite_multiplies_in_its_own_values() {
    let (_, after) = multiply("lab", 8, TOP, RED, &[], 1);
    assert_near(&after[..3], &[67.0, 215.0, 208.0], 255.0, 2.0, "8 bit");
    let (_, after) = multiply("lab", 16, TOP, RED, &[], 1);
    assert_near(&after[..3], &[17118.0, 54969.0, 53157.0], 65535.0, 300.0, "16 bit");
}

/// Multiply with a neutral colour keeps a neutral `a` and `b` (the middle is exactly 128/255), stroke after stroke, in
/// 16 bit where the stored value shows a drift of half a level.
#[test]
fn a_neutral_colour_keeps_a_neutral_lab_composite() {
    for color in [[255, 255, 255], [128, 128, 128], [0, 0, 0]] {
        let (before, after) = multiply("lab", 16, [128, 128, 128], color, &[], 10);
        for i in 1..3 {
            assert!((after[i] - before[i]).abs() * 65280.0 <= 1.0, "{color:?}, channel {i}: {} -> {}", before[i] * 65280.0, after[i] * 65280.0);
        }
    }
}
