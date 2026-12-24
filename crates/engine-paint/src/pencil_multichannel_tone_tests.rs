//! #27178: with every ink of an 8-bit Multichannel document targeted, the Pencil and the Brush write the grey of
//! their colour into each ink channel, which stores ink density: black is full ink and white is bare paper. One
//! targeted ink and 16-bit documents were not measured and take the stroke as before.

use serde_json::{Value, json};

use super::LiveStroke;
use crate::Session;

/// A 40x40 document of `mode` filled with `paper`, converted to Multichannel: every ink is the target.
fn session_in(mode: &str, depth: u32, paper: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": paper})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s
}

fn stroke(color: &str, extra: Value) -> Value {
    let mut p = json!({"points": [[20, 20]], "size": 13, "hardness": 1.0, "opacity": 1.0, "flow": 1.0, "color": color, "seed": 5});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    p
}

/// The tone (0 = full ink, 255 = paper) of every ink channel of `doc` at (x, y).
fn tones(doc: &photocraft_doc::Document, x: i32, y: i32) -> Vec<i32> {
    doc.channels.iter().filter(|c| c.spot.is_some()).map(|c| ((1.0 - c.surface.rgba(x, y)[0]) * 255.0).round() as i32).collect()
}

fn active_tones(s: &Session) -> Vec<i32> {
    tones(&s.active().unwrap().doc, 20, 20)
}

fn painted(cmd: &str, paper: &str, color: &str, extra: Value) -> Vec<i32> {
    let mut s = session_in("rgb", 8, paper);
    s.execute(cmd, stroke(color, extra)).unwrap();
    active_tones(&s)
}

#[test]
fn the_pencil_writes_the_measured_grey_into_every_ink() {
    for (color, want) in [("#1e78c8", 93), ("#ff0000", 107), ("#00ff00", 211), ("#0000ff", 51)] {
        let got = painted("paint.pencil", "#ffffff", color, json!({}));
        assert!(got.len() == 3 && got.iter().all(|v| (v - want).abs() <= 1), "{color}: want {want} in every ink, got {got:?}");
    }
}

#[test]
fn black_paints_full_ink_and_white_removes_it() {
    for cmd in ["paint.pencil", "paint.stroke"] {
        assert_eq!(painted(cmd, "#ffffff", "#000000", json!({})), [0; 3], "{cmd}: black on paper");
        assert_eq!(painted(cmd, "#336699", "#ffffff", json!({})), [255; 3], "{cmd}: white on ink");
    }
}

#[test]
fn the_target_the_canvas_sends_paints_the_same_as_no_target() {
    // The canvas names the first ink while every ink is targeted.
    for cmd in ["paint.pencil", "paint.stroke"] {
        assert_eq!(painted(cmd, "#ffffff", "#000000", json!({"target": {"channel": 0}})), [0; 3], "{cmd}");
    }
}

#[test]
fn half_opacity_lands_halfway_to_full_ink() {
    for cmd in ["paint.pencil", "paint.stroke"] {
        let got = painted(cmd, "#ffffff", "#000000", json!({"opacity": 0.5}));
        assert!(got.iter().all(|v| (v - 128).abs() <= 1), "{cmd}: {got:?}");
    }
}

#[test]
fn a_document_with_one_ink_is_painted_dark_too() {
    let mut s = session_in("grayscale", 8, "#ffffff");
    s.execute("paint.pencil", stroke("#000000", json!({}))).unwrap();
    assert_eq!(active_tones(&s), [0]);
}

#[test]
fn a_filled_brush_region_prints_black_as_ink() {
    let mut s = session_in("rgb", 8, "#ffffff");
    s.execute("paint.stroke", stroke("#000000", json!({"points": [[5, 5], [35, 5], [20, 35]], "fill": true}))).unwrap();
    assert_eq!(active_tones(&s), [0; 3]);
}

#[test]
fn auto_erase_swaps_between_ink_and_paper() {
    let mut s = session_in("rgb", 8, "#ffffff");
    s.execute("tools.setColors", json!({"foreground": "#ff0000", "background": "#ffffff"})).unwrap();
    let click = json!({"points": [[20, 20]], "size": 5, "autoErase": true});
    let mut seen = Vec::new();
    for _ in 0..3 {
        s.execute("paint.pencil", click.clone()).unwrap();
        seen.push(active_tones(&s));
    }
    assert_eq!(seen, [[107; 3], [255; 3], [107; 3]]);
}

#[test]
fn the_live_stroke_shows_every_ink_as_the_release_commits_it() {
    for cmd in ["paint.pencil", "paint.stroke"] {
        let mut s = session_in("rgb", 8, "#336699");
        let line = json!({"points": [[10, 20], [30, 20]], "hardness": 0.5, "target": {"channel": 0}});
        let mut live = LiveStroke::begin_with(&s, cmd, &stroke("#1e78c8", json!({"points": [[10, 20]], "hardness": 0.5, "target": {"channel": 0}}))).unwrap();
        let first = tones(&live.doc, 10, 20);
        live.push(&[photocraft_paint::StrokePoint::new(30.0, 20.0, 1.0)]).unwrap();
        s.execute(cmd, stroke("#1e78c8", line)).unwrap();
        let committed = &s.active().unwrap().doc;
        assert_eq!(first, tones(committed, 10, 20), "{cmd}: the press already shows the ink");
        for (x, y) in [(20, 20), (30, 20), (30, 25), (20, 14), (2, 2)] {
            assert_eq!(tones(&live.doc, x, y), tones(committed, x, y), "{cmd}: live and committed inks at {x},{y}");
        }
    }
}

#[test]
fn one_targeted_ink_takes_the_stroke_as_before() {
    for cmd in ["paint.pencil", "paint.stroke"] {
        let mut s = session_in("rgb", 8, "#808080");
        s.execute("channel.target", json!({"channel": {"alpha": 1}})).unwrap();
        let before = active_tones(&s);
        s.execute(cmd, stroke("#ffffff", json!({}))).unwrap();
        assert_eq!(active_tones(&s), [before[0], 0, before[2]], "{cmd}");
    }
}

#[test]
fn a_16_bit_document_takes_the_stroke_as_before() {
    let mut s = session_in("rgb", 16, "#808080");
    s.execute("paint.pencil", stroke("#ffffff", json!({}))).unwrap();
    assert_eq!(active_tones(&s), [0; 3]);
}

#[test]
fn a_stroke_on_every_ink_is_one_undo_step() {
    let mut s = session_in("rgb", 8, "#336699");
    let before = active_tones(&s);
    let steps = s.active().unwrap().history.past_len();
    s.execute("paint.pencil", stroke("#000000", json!({}))).unwrap();
    let st = s.active().unwrap();
    assert_eq!((st.history.past_len(), st.history.entries().last().map(String::as_str)), (steps + 1, Some("Pencil")));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(active_tones(&s), before);
}
