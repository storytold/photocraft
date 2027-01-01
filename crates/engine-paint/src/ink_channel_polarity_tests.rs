//! #28466: a spot channel and one Multichannel ink store ink, and the tools paint their tone: black is full ink, white
//! none, and blend modes work on the tone. Expected numbers are the measured levels (0 = full ink, 255 = none).

use serde_json::{Value, json};

use super::LiveStroke;
use crate::Session;

/// A 24x24 document of `mode` (made at 16 bits for 32, then converted) whose spot channel (one ink of a Multichannel document) is the target, at tone `level`.
pub(super) fn session(mode: &str, depth: u32, level: u8) -> Session {
    let mut s = crate::session();
    let made = if matches!(mode, "multichannel" | "indexed") { "rgb" } else { mode };
    s.execute("file.new", json!({"width": 24, "height": 24, "mode": made, "depth": depth.min(16), "background": "white"})).unwrap();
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
    if depth == 32 {
        // New Spot Channel is not available in 32-bit documents (#32128), but a document can hold the channel.
        s.execute("image.mode.bits32", json!({})).unwrap();
    }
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

/// An ink channel that cannot be turned into tone refuses the edit, and the live stroke refuses to start, instead of
/// aborting on the new tiles; the document is as it was.
#[test]
fn an_ink_channel_that_cannot_be_turned_to_tone_refuses_the_stroke() {
    for (cmd, p) in [
        ("paint.stroke", click("#000000", json!({}))),
        ("paint.pencil", click("#000000", json!({}))),
        ("paint.bucket", json!({"x": 12, "y": 12, "color": "#000000"})),
    ] {
        let mut s = session("multichannel", 8, 128);
        let doc = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        crate::allocation::fail_next_for_test();
        let result = s.execute(cmd, p.clone());
        let _ = crate::allocation::capacity::<u8>(0, "reset the failpoint");
        let err = result.unwrap_err().to_string();
        assert!(err.contains("painting an ink channel"), "{cmd}: {err}");
        assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc), "{cmd}");
        assert_eq!(s.active().unwrap().history.past_len(), history, "{cmd}");
    }
    let s = session("multichannel", 8, 128);
    crate::allocation::fail_next_for_test();
    let live = LiveStroke::begin(&s, &click("#000000", json!({})));
    let _ = crate::allocation::capacity::<u8>(0, "reset the failpoint");
    assert!(live.is_err_and(|e| e.to_string().contains("painting an ink channel")));
}

/// Outline Fill turns only the tiles under its outline into tone: a fill across two tiles of a channel that differs
/// from tile to tile paints both, and the tiles beside it keep their ink.
#[test]
fn an_outline_fill_across_tiles_paints_them_and_spares_the_rest() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 300, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    let target = s.execute("channel.newSpot", json!({"name": "Ink", "color": "#ff0000", "solidity": 50})).unwrap()["channel"].as_u64().unwrap();
    s.execute("channel.target", json!({"channel": {"alpha": target}})).unwrap();
    let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
    for (i, tx) in [0, 256, 512].into_iter().enumerate() {
        doc.channels[target as usize].surface.fill_rect(photocraft_geom::Rect::new(tx, 0, tx + 256, 256), &[0.2 + 0.2 * i as f32]);
    }
    let outside = doc.channels[target as usize].surface.pixel(520, 100)[0];
    s.execute("paint.outlineFill", json!({"points": [[200, 50], [300, 50], [300, 150], [200, 150]], "color": "#000000"})).unwrap();
    let ink = |x, y| s.active().unwrap().doc.channels[target as usize].surface.pixel(x, y)[0];
    assert_eq!((ink(210, 60), ink(290, 140)), (1.0, 1.0), "black is full ink on both tiles");
    assert_eq!(ink(520, 100), outside);
    assert!((ink(100, 100) - 0.2).abs() < 0.01 && (ink(400, 200) - 0.4).abs() < 0.01, "the pixels around it are as they were");
}

/// The Paint Bucket finds its flood on the tone of the channel but turns over only the tiles under the region it fills:
/// it fills what it fills on an alpha channel that holds the tone, and the tiles beside it keep their very tiles.
#[test]
fn a_paint_bucket_turns_only_the_tiles_under_its_region_and_fills_as_on_the_whole_tone() {
    for (extra, at) in
        [(json!({}), 100), (json!({"tolerance": 150, "contiguous": false, "antiAlias": false}), 300), (json!({"contents": "foreground", "opacity": 50}), 100)]
    {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 768, "height": 300, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
        s.execute("channel.newSpot", json!({"name": "Ink", "color": "#ff0000", "solidity": 50})).unwrap();
        s.execute("channel.new", json!({"name": "Tone"})).unwrap();
        let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
        for (i, tx) in [0, 256, 512].into_iter().enumerate() {
            let r = photocraft_geom::Rect::new(tx, 0, tx + 256, 512);
            let ink = 0.2 + 0.2 * i as f32;
            doc.channels[0].surface.fill_rect(r, &[ink]);
            doc.channels[1].surface.fill_rect(r, &[1.0 - ink]);
        }
        let original = s.active().unwrap().doc.channels[0].surface.clone();
        let mut p = json!({"x": at, "y": 100, "color": "#303030"});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let with = |channel: usize| {
            let mut p = p.clone();
            p["target"] = json!({"channel": channel});
            p
        };
        s.execute("paint.bucket", with(0)).unwrap();
        s.execute("paint.bucket", with(1)).unwrap();
        let doc = &s.active().unwrap().doc;
        let (ink, tone) = (&doc.channels[0].surface, &doc.channels[1].surface);
        assert!(ink.changed_rect(&original).is_some_and(|r| !r.is_empty()), "{extra}: the fill paints");
        for (c, tile) in ink.tiles() {
            let same = tile.bytes().iter().zip(tone.tile(*c).unwrap().bytes().iter()).all(|(ink, tone)| *ink == !*tone);
            assert!(same, "{extra}: tile {c:?}");
        }
        let far = photocraft_geom::TileCoord::new(2, 0);
        if at == 100 {
            assert!(std::sync::Arc::ptr_eq(ink.tile(far).unwrap(), original.tile(far).unwrap()), "{extra}: a tile far off");
        }
    }
}

/// The Pencil's working-Gray conversion is for the inks of a Multichannel document: its Quick Mask keeps the colour
/// it had before, so a non-grey colour writes what the Quick Mask of an RGB document does.
#[test]
fn a_pencil_on_the_quick_mask_of_a_multichannel_document_does_not_take_the_ink_grey() {
    let level = |mode: &str| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 24, "height": 24, "mode": if mode == "multichannel" { "rgb" } else { mode }, "depth": 8})).unwrap();
        if mode == "multichannel" {
            s.execute("image.mode.multichannel", json!({})).unwrap();
        }
        s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        s.execute("paint.pencil", click("#c83c3c", json!({"target": "quickMask"}))).unwrap();
        s.active().unwrap().doc.quick_mask.as_ref().unwrap().surface.sample_channel(12, 12, 0)
    };
    assert_eq!(level("multichannel"), level("rgb"), "as the Quick Mask of an RGB document, not the managed grey of a CMYK one ({})", level("cmyk"));
}

/// Fill from History reads a channel of an earlier state in the polarity of that state: when Channel Options has since
/// turned the alpha channel into a spot channel (which stores its samples the other way round) the fill is refused,
/// instead of painting the opposite level, and the channel stays as it was.
#[test]
fn fill_from_history_refuses_a_state_in_which_the_channel_was_not_a_spot_channel() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    s.execute("edit.fill", json!({"contents": "white"})).unwrap();
    let state = s.active().unwrap().history.past_len();
    s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": "spot", "color": "#ff0000"})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let err = s.execute("edit.fill", json!({"contents": "history", "state": state})).unwrap_err().to_string();
    assert!(err.contains("the channel was the same kind"), "{err}");
    assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc));
    // A state in which it was a spot channel too still fills.
    let state = s.active().unwrap().history.past_len();
    s.execute("edit.fill", json!({"contents": "black"})).unwrap();
    s.execute("edit.fill", json!({"contents": "history", "state": state})).unwrap();
}

/// Define Brush Preset from a spot channel reads its ink as the tip's density: where black painted full ink the tip
/// is solid, as the channel shows it alone.
#[test]
fn define_brush_from_a_spot_channel_takes_ink_as_density() {
    let mut s = session("rgb", 8, 255);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 24, "height": 24})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#000000"})).unwrap();
    s.execute("brush.defineFromSelection", json!({"name": "Ink tip"})).unwrap();
    let super::TipShape::Sampled(tip) = &*s.tools.brush.tip else { panic!("expected a sampled tip") };
    assert!(tip.get(4, 4) > 0.9, "a solid ink makes a solid tip: {}", tip.get(4, 4));
}

/// A stroke turns only the tiles into tone that it gets to (the rest keep their very tiles), and still paints what the
/// same stroke paints on an alpha channel that holds the tone, live and committed: across tiles that all differ, with a
/// smoothing tail, a mirror and a mirror that joins late.
#[test]
fn a_stroke_turns_only_the_tiles_it_covers_and_paints_as_on_the_whole_tone() {
    use photocraft_paint::StrokePoint;
    let points = [[230, 60], [300, 90], [420, 200], [500, 270], [530, 300]];
    let cases = [
        ("paint.stroke", json!({}), None),
        ("paint.stroke", json!({"mode": "multiply", "opacity": 0.5, "brush": {"smoothing": {"amount": 0.6, "catchUpOnEnd": true}}}), None),
        ("paint.stroke", json!({"brush": {"hardness": 0.3}}), Some(json!({"mode": "vertical"}))),
        ("paint.pencil", json!({"autoErase": true}), Some(json!({"mode": "horizontal", "center": [1000, 60]}))),
    ];
    for (cmd, extra, symmetry) in cases {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 2048, "height": 768, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
        s.execute("channel.newSpot", json!({"name": "Ink", "color": "#ff0000", "solidity": 50})).unwrap();
        s.execute("channel.new", json!({"name": "Tone"})).unwrap();
        if let Some(axis) = &symmetry {
            s.execute("paint.setSymmetry", axis.clone()).unwrap();
        }
        let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
        let bounds = doc.bounds();
        for (n, c) in bounds.tiles().enumerate() {
            let level = |i: usize| (i.wrapping_mul(31) ^ (n * 37)) as u8;
            doc.channels[0].surface.tile_mut(c).bytes_mut().iter_mut().enumerate().for_each(|(i, b)| *b = level(i));
            doc.channels[1].surface.tile_mut(c).bytes_mut().iter_mut().enumerate().for_each(|(i, b)| *b = !level(i));
        }
        let original = s.active().unwrap().doc.channels[0].surface.clone();
        let params = |channel: usize, points: Value| {
            let mut p = click("#dc1e1e", extra.clone());
            p["size"] = json!(30);
            p["target"] = json!({"channel": channel});
            p["points"] = points;
            p
        };
        let live = |channel: usize| {
            let mut live = LiveStroke::begin_with(&s, cmd, &params(channel, json!([points[0]]))).unwrap();
            for q in &points[1..] {
                live.push(&[StrokePoint::new(f64::from(q[0]), f64::from(q[1]), 1.0)]).unwrap();
            }
            live
        };
        let (ink, alpha) = (live(0), live(1));
        let turned = ink.tone.as_ref().unwrap().painted.tile_count();
        assert!(turned > 0 && turned * 2 <= original.tile_count(), "{cmd} {extra}: {turned} of {} tiles turned over", original.tile_count());
        s.execute(cmd, params(0, json!(points))).unwrap();
        s.execute(cmd, params(1, json!(points))).unwrap();
        let committed = &s.active().unwrap().doc;
        for (what, ink, alpha) in [("live", &ink.doc, &alpha.doc), ("committed", committed, committed)] {
            let (ink, alpha) = (&ink.channels[0].surface, &alpha.channels[1].surface);
            assert!(ink.changed_rect(&original).is_some_and(|r| !r.is_empty()), "{cmd} {extra}: the {what} stroke paints");
            for (c, tile) in ink.tiles() {
                let same = tile.bytes().iter().zip(alpha.tile(*c).unwrap().bytes().iter()).all(|(ink, tone)| *ink == !*tone);
                assert!(same, "{cmd} {extra}: {what} tile {c:?}");
            }
            let last = photocraft_geom::TileCoord::new(4, 2);
            assert!(std::sync::Arc::ptr_eq(ink.tile(last).unwrap(), original.tile(last).unwrap()), "{cmd} {extra}: {what}, a tile far off");
        }
    }
}

/// When one ink of a stroke on every ink fails, the whole stroke has failed: it takes no more points and is not offered
/// to the commit, which would show the inks out of step.
#[test]
fn a_stroke_on_every_ink_stays_failed_when_one_ink_fails() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    let mut live = LiveStroke::begin(&s, &click("#000000", json!({}))).unwrap();
    live.plates.last_mut().unwrap().1.tone_failed = true;
    let point = [photocraft_paint::StrokePoint::new(16.0, 12.0, 1.0)];
    assert!(live.push(&point).is_err());
    let points = live.points.len();
    assert!(live.push(&point).is_err());
    assert_eq!(live.points.len(), points, "a failed stroke takes no more points");
    assert!(live.into_commit().is_err());
}
