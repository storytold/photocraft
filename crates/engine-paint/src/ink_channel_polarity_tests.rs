//! #28466: a spot channel and one Multichannel ink store ink, and the tools paint their tone: black is full ink, white
//! none, and blend modes work on the tone. Expected numbers are the measured levels (0 = full ink, 255 = none).

use serde_json::{Value, json};

use super::LiveStroke;
use crate::Session;

/// A 24x24 document of `mode` whose spot channel (one ink of a Multichannel document) is the target, at tone `level`.
pub(super) fn session(mode: &str, depth: u32, level: u8) -> Session {
    let mut s = crate::session();
    let made = if matches!(mode, "multichannel" | "indexed") { "rgb" } else { mode };
    s.execute("file.new", json!({"width": 24, "height": 24, "mode": made, "depth": depth, "background": "white"})).unwrap();
    let target = match mode {
        "multichannel" => {
            s.execute("image.mode.multichannel", json!({})).unwrap();
            1
        }
        _ => {
            if mode == "indexed" {
                s.execute("image.mode.indexedColor", json!({})).unwrap();
            }
            s.execute("channel.newSpot", json!({"name": "Ink", "color": "#ff0000", "solidity": 50})).unwrap()["channel"].as_u64().unwrap()
        }
    };
    s.execute("channel.target", json!({"channel": {"alpha": target}})).unwrap();
    let ink = 1.0 - f32::from(level) / 255.0;
    let st = s.active_mut().unwrap();
    let doc = std::sync::Arc::make_mut(st.doc_mut());
    let bounds = doc.bounds();
    doc.channels[target as usize].surface.fill_rect(bounds, &[ink]);
    s
}

/// The tone of channel `k` in the middle, in 8-bit levels.
pub(super) fn tone_of(doc: &photocraft_doc::Document, k: usize) -> f32 {
    (1.0 - doc.channels[k].surface.rgba(12, 12)[0]) * 255.0
}

pub(super) fn tone(s: &Session) -> f32 {
    let crate::channel_cmds::ChannelTarget::Alpha(k) = s.active().unwrap().channel_view.target else { panic!("a channel is the target") };
    tone_of(&s.active().unwrap().doc, k)
}

/// A hard click of the Brush, opaque unless `extra` says otherwise.
pub(super) fn click(color: &str, extra: Value) -> Value {
    let mut p = json!({"points": [[12, 12]], "size": 13, "hardness": 1.0, "opacity": 1.0, "flow": 1.0, "color": color, "seed": 5});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    p
}

#[test]
fn black_is_full_ink_and_white_none_with_every_tool() {
    for (mode, depth) in [("multichannel", 8), ("multichannel", 16), ("rgb", 8), ("rgb", 16), ("cmyk", 8), ("lab", 8), ("grayscale", 8), ("indexed", 8)] {
        for (color, want) in [("#000000", 0.0), ("#ffffff", 255.0)] {
            for (cmd, p) in [
                ("paint.stroke", click(color, json!({}))),
                ("paint.pencil", click(color, json!({}))),
                ("paint.stroke", click(color, json!({"points": [[2, 2], [22, 2], [12, 22]], "fill": true}))),
                ("paint.stroke", click("#808080", json!({"erase": true}))),
                ("edit.fill", json!({"contents": "color", "color": color})),
                ("edit.clear", json!({})),
                ("paint.bucket", json!({"x": 12, "y": 12, "color": color})),
                ("paint.outlineFill", json!({"points": [[2, 2], [22, 2], [22, 22], [2, 22]], "color": color})),
            ] {
                let mut s = session(mode, depth, 128);
                s.execute("tools.setColors", json!({"foreground": "#808080", "background": color})).unwrap();
                s.execute(cmd, p.clone()).unwrap();
                assert_eq!(tone(&s), want, "{mode}/{depth} {cmd} {p}");
            }
        }
        let mut s = session(mode, depth, 0);
        if mode != "indexed" {
            s.execute("edit.fill", json!({"contents": "gray"})).unwrap();
            assert!((tone(&s) - 128.0).abs() < 0.01, "{mode}/{depth}: 50% Gray stores {}", tone(&s));
        }
    }
}

#[test]
fn opacity_and_blend_modes_work_on_the_tone() {
    // One click with 220,30,30 on a spot channel of an RGB document at 153.
    for (extra, want) in [
        (json!({"opacity": 0.5}), 120.0),
        (json!({"mode": "multiply"}), 52.0),
        (json!({"mode": "screen"}), 188.0),
        (json!({"mode": "darken"}), 87.0),
        (json!({"mode": "lighten"}), 153.0),
    ] {
        for cmd in ["paint.stroke", "paint.pencil"] {
            let mut s = session("rgb", 8, 153);
            let p = click("#dc1e1e", extra.clone());
            let live = LiveStroke::begin_with(&s, cmd, &p).unwrap();
            s.execute(cmd, p).unwrap();
            assert!((tone(&s) - want).abs() <= 2.0, "{cmd} {extra}: {} for {want}", tone(&s));
            assert_eq!(tone_of(&live.doc, 0), tone(&s), "{cmd} {extra}: the live stroke");
        }
        for (cmd, mut p) in [("edit.fill", json!({"contents": "color", "color": "#dc1e1e"})), ("paint.bucket", json!({"x": 12, "y": 12, "color": "#dc1e1e"}))] {
            let mut s = session("rgb", 8, 153);
            p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            if extra.get("opacity").is_some() {
                p["opacity"] = json!(50);
            }
            s.execute(cmd, p).unwrap();
            assert!((tone(&s) - want).abs() <= 2.0, "{cmd} {extra}: {} for {want}", tone(&s));
        }
    }
}

#[test]
fn a_multiply_stroke_on_every_ink_adds_ink_whatever_its_history_key() {
    // #29119, and an all-ink stroke that brings its own `coalesce` key.
    for (color, mode, want) in [("#000000", "multiply", 0.0), ("#ffffff", "multiply", 128.0), ("#ffffff", "screen", 255.0), ("#000000", "screen", 128.0)] {
        for cmd in ["paint.stroke", "paint.pencil"] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 24, "height": 24, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
            s.execute("image.mode.multichannel", json!({})).unwrap();
            s.execute("edit.fill", json!({"contents": "gray"})).unwrap();
            let p = click(color, json!({"mode": mode, "coalesce": "mine"}));
            let live = LiveStroke::begin_with(&s, cmd, &p).unwrap();
            s.execute(cmd, p).unwrap();
            for k in 0..3 {
                let got = tone_of(&s.active().unwrap().doc, k);
                assert!((got - want).abs() < 0.01, "{cmd} {mode} {color}: ink {k} is {got}");
                assert_eq!(tone_of(&live.doc, k), got, "{cmd} {mode} {color}: live ink {k}");
            }
        }
    }
}

#[test]
fn a_flat_pattern_writes_its_grey() {
    for mode in ["multichannel", "rgb"] {
        for cmd in ["edit.fill", "paint.bucket"] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 8, "height": 8, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
            s.execute("edit.fill", json!({"contents": "color", "color": "#dc1e1e"})).unwrap();
            s.execute("edit.definePattern", json!({"name": "Flat"})).unwrap();
            s.execute("file.new", json!({"width": 24, "height": 24, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
            let k = if mode == "rgb" {
                s.execute("channel.newSpot", json!({"name": "Ink", "color": "#ff0000", "solidity": 50})).unwrap()["channel"].as_u64().unwrap()
            } else {
                s.execute("image.mode.multichannel", json!({})).unwrap();
                1
            };
            s.execute("channel.target", json!({"channel": {"alpha": k}})).unwrap();
            s.execute(cmd, json!({"contents": "pattern", "pattern": "Flat", "x": 12, "y": 12})).unwrap();
            assert!((tone(&s) - 87.0).abs() <= 1.0, "{mode} {cmd}: {}", tone(&s));
        }
    }
}

#[test]
fn a_32_bit_sample_a_stroke_leaves_alone_keeps_its_bits() {
    let mut s = session("rgb", 32, 0);
    let ink = 0.123_456_79_f32;
    let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
    let bounds = doc.bounds();
    doc.channels[0].surface.fill_rect(bounds, &[ink]);
    s.execute("paint.stroke", click("#000000", json!({"size": 5}))).unwrap();
    assert_eq!(tone(&s), 0.0);
    assert_eq!(s.active().unwrap().doc.channels[0].surface.pixel(2, 12)[0].to_bits(), ink.to_bits());
}
