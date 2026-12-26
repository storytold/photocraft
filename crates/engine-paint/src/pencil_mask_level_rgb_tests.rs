//! #28555: on a layer mask, an alpha channel or in Quick Mask of an RGB document the Pencil writes the
//! measured grey level of its colour (0.30 R + 0.59 G + 0.11 B, whole levels in 8 bit only) at every depth.

use serde_json::{Value, json};

use super::LiveStroke;
use crate::Session;

const TARGETS: [&str; 4] = ["layer mask", "adjustment mask", "alpha channel", "quick mask"];

fn rgb(c: [u8; 3]) -> [f32; 4] {
    let [r, g, b] = c.map(|v| f32::from(v) / 255.0);
    [r, g, b, 1.0]
}

/// An RGB document with `target` ready to paint on, and the stroke's `target` parameter.
fn session(depth: u32, target: &str) -> (Session, Value) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "mode": "rgb", "depth": depth, "background": "white"})).unwrap();
    let param = match target {
        "layer mask" => {
            s.execute("layer.new.layer", json!({})).unwrap();
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            json!("mask")
        }
        "adjustment mask" => {
            s.execute("layer.newAdjustmentLayer.levels", json!({})).unwrap();
            let st = s.active().unwrap();
            if st.doc.layer(st.active_layer.unwrap()).unwrap().mask.is_none() {
                s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            }
            json!("mask")
        }
        "group mask" => {
            s.execute("layer.new.group", json!({})).unwrap();
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            json!("mask")
        }
        "alpha channel" => {
            s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
            json!({"channel": 0})
        }
        _ => {
            s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
            json!("quickMask")
        }
    };
    (s, param)
}

/// The 3×3 pixels in the middle of the stroke, as `doc` stores them on the target.
fn samples(s: &Session, doc: &photocraft_doc::Document, param: &Value) -> Vec<f32> {
    let surface = crate::channel_cmds::read_target_surface(doc, s.active().unwrap().active_layer, &json!({"target": param})).unwrap();
    (11..14).flat_map(|y| (11..14).map(move |x| surface.sample_channel(x, y, 0))).collect()
}

/// One Pencil click; the live stroke must show what the command commits.
fn click(s: &mut Session, param: &Value, auto_erase: bool) -> Vec<f32> {
    let p = json!({"points": [[12, 12]], "size": 9, "target": param, "autoErase": auto_erase});
    let live = LiveStroke::begin_with(s, "paint.pencil", &p).unwrap();
    let preview = samples(s, &live.doc, param);
    s.execute("paint.pencil", p).unwrap();
    let committed = samples(s, &s.active().unwrap().doc, param);
    assert_eq!(preview, committed, "live and committed pixels");
    committed
}

#[track_caller]
fn assert_level(got: &[f32], want: f32, tolerance: f32, what: &str) {
    assert!(got.iter().all(|v| (v - want).abs() <= tolerance), "{what}: want {want}, got {got:?}");
}

#[test]
fn the_pencil_writes_the_measured_level_at_every_depth() {
    // Foreground, then the measured levels in 8, 16 and 32 bit.
    let measured = [
        ([220, 30, 30], 87.0, 22360.0, 0.3412),
        ([0, 200, 0], 118.0, 30326.0, 0.4627),
        ([0, 0, 255], 28.0, 7208.0, 0.1100),
        ([30, 120, 200], 102.0, 26162.0, 0.3992),
        ([128, 128, 128], 128.0, 32895.0, 0.5020),
        ([200, 200, 200], 200.0, 51399.0, 0.7843),
        ([0, 0, 0], 0.0, 0.0, 0.0),
        ([255, 255, 255], 255.0, 65535.0, 1.0),
    ];
    for (i, (fg, l8, l16, l32)) in measured.into_iter().enumerate() {
        for (d, (depth, want, tolerance)) in [(8, l8 / 255.0, 0.1 / 255.0), (16, l16 / 65535.0, 2.0 / 65535.0), (32, l32, 0.0002)].into_iter().enumerate() {
            let target = TARGETS[(i + d) % 4];
            let (mut s, param) = session(depth, target);
            s.tools.foreground = rgb(fg);
            let got = click(&mut s, &param, false);
            assert_level(&got, want, tolerance, &format!("{target}, {depth} bit, {fg:?}"));
        }
    }
}

#[test]
fn auto_erase_switches_between_the_levels_of_both_colours() {
    for target in TARGETS {
        for (depth, blue, green) in [(8, 28.0 / 255.0, 118.0 / 255.0), (16, 7208.0 / 65535.0, 30326.0 / 65535.0), (32, 0.1100, 0.4627)] {
            let (mut s, param) = session(depth, target);
            let what = format!("{target}, {depth} bit");
            (s.tools.foreground, s.tools.background) = (rgb([0, 0, 255]), rgb([0, 200, 0]));
            for want in [blue, green, blue, green] {
                assert_level(&click(&mut s, &param, true), want, 0.0002, &what);
            }
            // After a swap the stroke starts on the level the background was painted with.
            (s.tools.foreground, s.tools.background) = (s.tools.background, s.tools.foreground);
            assert_level(&click(&mut s, &param, true), blue, 0.0002, &format!("{what}, swapped"));
        }
    }
}

#[test]
fn a_group_mask_keeps_the_channel_conversion() {
    // Not measured, so the plain luma stays (blue 0.114, not 0.1100).
    let (mut s, param) = session(16, "group mask");
    s.tools.foreground = rgb([0, 0, 255]);
    let luma = photocraft_color::convert::rgb_to_gray([0.0, 0.0, 1.0]);
    assert_level(&click(&mut s, &param, false), luma, 2.0 / 65535.0, "group mask");
}
