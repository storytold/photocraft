//! #28564: Multiply on two or more targeted CMYK or Lab channels blends the stored values.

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

/// 1 = no ink: each click multiplies by the colour's own channel value.
#[test]
fn cmyk_channels_multiply_by_ink() {
    for (depth, full) in [(8, 255.0), (16, 65535.0)] {
        let (mut s, params) = session("cmyk", depth, TOP, RED, &[0, 1]);
        s.execute("paint.pencil", params).unwrap();
        let color = stored(&s, &s.active().unwrap().doc);
        let (before, after) = multiply("cmyk", depth, TOP, RED, &[0, 1], 2);
        let want = [0, 1].map(|i| 1.0 - (1.0 - before[i]) * (1.0 - color[i]).powi(2));
        assert_near(&after[..2], &want.map(|v| v * full), full, full / 255.0, "cyan and magenta");
        assert_eq!(before[2..], after[2..], "the other channels stay");
    }
}

/// The composite still multiplies in RGB.
#[test]
fn the_composite_target_keeps_multiplying_in_rgb() {
    for mode in ["cmyk", "lab"] {
        let (mut s, mut params) = session(mode, 16, TOP, [128, 128, 128], &[]);
        params["mode"] = json!("multiply");
        s.execute("paint.pencil", params).unwrap();
        let doc = &s.active().unwrap().doc;
        let layer = s.active().unwrap().active_layer.unwrap();
        let [r, g, b, _] = doc.layer(layer).unwrap().surface().unwrap().rgba(12, 12);
        assert_near(&[r, g, b], &[100.0, 50.0, 25.0], 255.0, 4.0, mode);
    }
}
