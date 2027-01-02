//! #14701: the History Brush in Normal mode restores the source state's pixels, transparency
//! included, instead of laying them over what is there now. Painting a moved subject's new place
//! from the state before the move clears it again (no "ghost" double image), at the stroke's
//! opacity, and the live stroke shows what the commit paints. Other modes still composite.

use serde_json::json;

use super::*;
use crate::retouch_cmds::LiveRetouchExt;

const W: i32 = 48;
const H: i32 = 16;
const RED: [f32; 4] = [0.8, 0.1, 0.1, 1.0];

/// A `depth` RGB document with a layer over the Background holding a red subject on its left
/// half (History row 2), then the subject moved to the right half (row 3, the current state).
fn moved(depth: u64) -> Session {
    moved_in_color_mode(depth, "rgb")
}

fn moved_in_color_mode(depth: u64, mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "depth": depth, "mode": mode})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    for left in [true, false] {
        s.edit("setup", |doc, active| {
            let b = doc.bounds();
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = surf.format();
            let data: Vec<f32> = (b.y0..b.y1)
                .flat_map(|y| (b.x0..b.x1).map(move |x| (x, y)))
                .flat_map(|(x, _)| photocraft_raster::from_rgba(&fmt, if (x < W / 2) == left { RED } else { [0.0; 4] }))
                .collect();
            surf.write_region(b, &data);
            Ok(())
        })
        .unwrap();
    }
    s
}

/// A stroke across the whole layer from History row 2 (the subject still on the left).
fn stroke(extra: Value) -> Value {
    let mut p = json!({"points": [[0, 8], [W, 8]], "size": 40, "hardness": 100, "state": 2});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(extra.clone());
    }
    p
}

fn layer_rgba(doc: &Document, s: &Session, x: i32, y: i32) -> [f32; 4] {
    doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

fn close(a: [f32; 4], b: [f32; 4], tol: f32) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= tol)
}

#[test]
fn history_brush_restores_transparency_from_the_source_state() {
    for depth in [8u64, 16, 32] {
        let mut s = moved(depth);
        s.execute("paint.historyBrush", stroke(json!({}))).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let (left, right) = (layer_rgba(&doc, &s, 8, 8), layer_rgba(&doc, &s, 40, 8));
        assert!(close(left, RED, 0.01), "depth {depth}: the subject comes back on the left: {left:?}");
        assert!(right[3] < 0.01, "depth {depth}: the moved subject is cleared, no ghost: {right:?}");
    }
}

#[test]
fn history_brush_restores_transparency_at_the_stroke_opacity() {
    for depth in [8u64, 16, 32] {
        let mut s = moved(depth);
        s.execute("paint.historyBrush", stroke(json!({"opacity": 50}))).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let (left, right) = (layer_rgba(&doc, &s, 8, 8), layer_rgba(&doc, &s, 40, 8));
        assert!((left[3] - 0.5).abs() < 0.01 && close([left[0], left[1], left[2], 1.0], RED, 0.01), "depth {depth}: half the subject back: {left:?}");
        assert!((right[3] - 0.5).abs() < 0.01 && close([right[0], right[1], right[2], 1.0], RED, 0.01), "depth {depth}: half cleared: {right:?}");
    }
}

#[test]
fn live_history_brush_shows_the_restored_transparency() {
    for depth in [8u64, 32] {
        let s = moved(depth);
        let live = super::super::LiveRetouch::begin(&s, "paint.historyBrush", &stroke(json!({}))).unwrap();
        let (left, right) = (layer_rgba(&live.doc, &s, 8, 8), layer_rgba(&live.doc, &s, 40, 8));
        assert!(close(left, RED, 0.01), "depth {depth}: {left:?}");
        assert!(right[3] < 0.01, "depth {depth}: the live stroke clears the moved subject: {right:?}");
    }
}

#[test]
fn pencil_erase_to_history_uses_the_same_footprint_as_the_pencil_eraser() {
    const CMD: &str = "paint.historyBrush";
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("grayscale", 32)] {
        for size in [2, 4, 9] {
            let points = [[12.4, 8.4]];
            let area = |doc: &Document, s: &Session, restored: bool| -> Vec<_> {
                (2..15).flat_map(|y| (6..19).map(move |x| (x, y))).filter(|&(x, y)| (layer_rgba(doc, s, x, y)[3] > 0.5) == restored).collect()
            };
            let mut plain = moved_in_color_mode(depth, mode);
            plain.execute("edit.undo", json!({})).unwrap();
            plain.execute("paint.pencil", json!({"points": points, "size": size, "erase": true})).unwrap();
            let expected = area(&plain.active().unwrap().doc, &plain, false);
            assert_eq!(expected.is_empty(), depth == 32 && size < 9, "{mode} {depth}-bit size {size}");
            if size == 9 {
                let widest_row = expected.iter().filter(|(_, y)| *y == 8).count();
                assert_eq!(widest_row, if depth == 32 { 5 } else { 9 }, "{mode} {depth}-bit");
            }

            let mut history = moved_in_color_mode(depth, mode);
            let params = json!({"points": points, "size": size, "eraseToHistory": true, "pencil": true, "state": 2});
            let live = super::super::LiveRetouch::begin(&history, CMD, &params).unwrap();
            assert_eq!(area(&live.doc, &history, true), expected, "{mode} {depth}-bit size {size}: preview");
            history.offer_live_retouch(live).unwrap();
            let committed = history.execute(CMD, params.clone()).unwrap();
            assert_eq!(committed["fromLive"], true);
            assert_eq!(area(&history.active().unwrap().doc, &history, true), expected, "{mode} {depth}-bit size {size}: live commit");

            let mut replay = moved_in_color_mode(depth, mode);
            replay.execute(CMD, params).unwrap();
            assert_eq!(area(&replay.active().unwrap().doc, &replay, true), expected, "{mode} {depth}-bit size {size}: replay");
        }
    }
}

#[test]
fn other_modes_and_locked_transparency_keep_compositing() {
    // Multiply of a transparent source changes nothing: the moved subject stays.
    let mut s = moved(8);
    s.execute("paint.historyBrush", stroke(json!({"mode": "multiply"}))).unwrap();
    let doc = s.active().unwrap().doc.clone();
    assert!(close(layer_rgba(&doc, &s, 40, 8), RED, 0.01));
    // Locked transparency keeps the layer's alpha: nothing to clear, nothing to restore.
    let mut s = moved(8);
    s.edit("lock", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().locks.transparency = true;
        Ok(())
    })
    .unwrap();
    s.execute("paint.historyBrush", stroke(json!({}))).unwrap();
    let doc = s.active().unwrap().doc.clone();
    assert!(close(layer_rgba(&doc, &s, 40, 8), RED, 0.01));
    assert!(layer_rgba(&doc, &s, 8, 8)[3] < 0.01);
}

/// #33979: below full Opacity or Flow the special eight blend modes scale the source colour before
/// the blend. Expected: the reference application's pixels for a grey and a green source over orange.
#[test]
fn special_blend_modes_scale_the_source_by_opacity_and_flow() {
    for depth in [8u64, 16] {
        special_blend_modes_match_the_reference(depth);
    }
}

fn special_blend_modes_match_the_reference(depth: u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "depth": depth, "mode": "rgb"})).unwrap();
    for (left, right) in [([128, 128, 128], [40, 160, 60]), ([200, 100, 50], [200, 100, 50])] {
        s.edit("setup", |doc, active| {
            let b = doc.bounds();
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = surf.format();
            let data: Vec<f32> = (b.y0..b.y1)
                .flat_map(|_| b.x0..b.x1)
                .flat_map(|x| {
                    let [r, g, b] = if x < W / 2 { left } else { right }.map(|v: u8| f32::from(v) / 255.0);
                    photocraft_raster::from_rgba(&fmt, [r, g, b, 1.0])
                })
                .collect();
            surf.write_region(b, &data);
            Ok(())
        })
        .unwrap();
    }
    for (mode, grey, green) in [
        ("colorBurn", [177, 34, 0], [144, 55, 0]),
        ("linearBurn", [124, 24, 0], [71, 43, 0]),
        ("colorDodge", [255, 143, 72], [221, 160, 58]),
        ("linearDodge", [255, 177, 127], [224, 196, 86]),
        ("vividLight", [200, 100, 50], [161, 118, 0]),
        ("linearLight", [200, 100, 50], [94, 138, 0]),
        ("hardMix", [255, 59, 0], [178, 106, 0]),
        // At 16 bit Difference fades the finished blend.
        if depth == 16 { ("difference", [123, 57, 67], [176, 76, 26]) } else { ("difference", [123, 23, 27], [176, 4, 14]) },
        // Not one of the eight: the finished blend, faded (computed values).
        ("multiply", [140, 70, 35], [99, 78, 27]),
    ] {
        for strength in ["opacity", "flow"] {
            // History row 1: the grey and green fill, under the orange one.
            let mut p = json!({"points": [[W / 2, 8]], "size": 40, "hardness": 100, "state": 1, "mode": mode});
            p[strength] = json!(60);
            let live = super::super::LiveRetouch::begin(&s, "paint.historyBrush", &p).unwrap();
            let shown = [14, 34].map(|x| layer_rgba(&live.doc, &s, x, 8));
            s.execute("paint.historyBrush", p).unwrap();
            let doc = s.active().unwrap().doc.clone();
            for (x, want, shown) in [(14, grey, shown[0]), (34, green, shown[1])] {
                let got = layer_rgba(&doc, &s, x, 8);
                let [r, g, b] = want.map(|v: u8| f32::from(v) / 255.0);
                assert!(close(got, [r, g, b, 1.0], 3.1 / 255.0), "{depth}-bit {mode}, {strength} 60 %, x {x}: {:?}, not {want:?}", got.map(|v| v * 255.0));
                assert!(close(shown, got, 1e-6), "{depth}-bit {mode}, {strength} 60 %, x {x}: the live stroke shows {shown:?}, not {got:?}");
            }
            s.execute("edit.undo", json!({})).unwrap();
        }
    }
}
