//! #10152: a spot channel stores ink but takes paint as the tone it shows: the Paint Bucket, a
//! gradient, Edit › Fill and the Brush lay solid ink with black and take it away with white.

use photocraft_doc::Document;
use serde_json::json;

use crate::Session;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "depth": 8})).unwrap();
    s
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn chan(s: &Session, i: usize, x: i32, y: i32) -> f32 {
    doc(s).channels[i].surface.sample_channel(x, y, 0)
}

fn rect(s: &mut Session, x: i32, y: i32, w: u32, h: u32, mode: &str) {
    s.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h, "mode": mode})).unwrap();
}

/// A document with an empty spot channel (no ink anywhere), targeted in the Channels panel.
fn spot_session() -> Session {
    let mut s = session();
    let r = s.execute("channel.newSpot", json!({"color": "#ff0000", "solidity": 100})).unwrap();
    let spot = r["channel"].as_u64().unwrap();
    s.execute("channel.target", json!({"channel": spot})).unwrap();
    assert_eq!(chan(&s, 0, 5, 5), 0.0, "no ink yet");
    s
}

/// CodeRabbit on #10217: a spot channel takes the Paint Bucket as the tone it shows. Black lays
/// solid ink, white takes it away; the paper around the selection keeps none.
#[test]
fn the_paint_bucket_fills_a_spot_channel_by_its_tone() {
    let mut s = spot_session();
    rect(&mut s, 0, 0, 10, 10, "replace");
    s.execute("paint.bucket", json!({"x": 5, "y": 5, "color": "#000000", "antiAlias": false})).unwrap();
    assert_eq!((chan(&s, 0, 5, 5), chan(&s, 0, 20, 15)), (1.0, 0.0), "black is solid ink, inside the selection only");
    s.execute("paint.bucket", json!({"x": 5, "y": 5, "color": "#ffffff", "antiAlias": false})).unwrap();
    assert_eq!(chan(&s, 0, 5, 5), 0.0, "white takes the ink away");
}

/// CodeRabbit on #10217: a black-to-white gradient on a spot channel is solid ink at black and
/// none at white, a gradient of the tone the channel shows.
#[test]
fn a_gradient_on_a_spot_channel_lays_ink_where_it_is_dark() {
    let mut s = spot_session();
    s.execute("paint.gradient", json!({"from": [0, 10], "to": [39, 10], "colors": ["#000000", "#ffffff"], "dither": false})).unwrap();
    let (left, mid, right) = (chan(&s, 0, 0, 10), chan(&s, 0, 20, 10), chan(&s, 0, 39, 10));
    assert!(left > 0.95 && right < 0.05, "ink at the black end, none at the white end: {left} {right}");
    assert!((mid - 0.5).abs() < 0.05, "half ink halfway: {mid}");
}

/// CodeRabbit on #10217: Edit › Fill on a spot channel fills its tone: black is solid ink, 50 %
/// gray half ink, white none. History Fill brings back the ink the channel stored.
#[test]
fn edit_fill_fills_a_spot_channel_by_its_tone() {
    let mut s = spot_session();
    rect(&mut s, 0, 0, 10, 10, "replace");
    s.execute("edit.fill", json!({"contents": "black"})).unwrap();
    assert_eq!((chan(&s, 0, 5, 5), chan(&s, 0, 20, 15)), (1.0, 0.0), "black is solid ink, inside the selection only");
    let inked = s.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].clone();
    s.execute("edit.fill", json!({"contents": "gray"})).unwrap();
    assert!((chan(&s, 0, 5, 5) - 0.5).abs() < 0.01, "gray is half ink: {}", chan(&s, 0, 5, 5));
    s.execute("edit.fill", json!({"contents": "color", "color": "#ffffff"})).unwrap();
    assert_eq!(chan(&s, 0, 5, 5), 0.0, "white is no ink");
    s.execute("edit.fill", json!({"contents": "history", "snapshot": inked})).unwrap();
    assert_eq!(chan(&s, 0, 5, 5), 1.0, "History Fill brings the stored ink back as ink");
}

/// The review on #10217: the Brush paints a spot channel by its tone: a black stroke is solid
/// ink, a white one over it takes the ink away.
#[test]
fn the_brush_paints_a_spot_channel_by_its_tone() {
    let mut s = spot_session();
    s.execute("paint.stroke", json!({"points": [[10, 10]], "size": 8, "hardness": 1.0, "color": "#000000"})).unwrap();
    assert_eq!((chan(&s, 0, 10, 10), chan(&s, 0, 30, 10)), (1.0, 0.0), "black is solid ink where the brush went");
    s.execute("paint.stroke", json!({"points": [[10, 10]], "size": 8, "hardness": 1.0, "color": "#ffffff"})).unwrap();
    assert_eq!(chan(&s, 0, 10, 10), 0.0, "white takes it away");
}

/// CodeRabbit on #10217: a blend mode works on the tone a spot channel shows, in the stroke the
/// canvas previews and in the one it commits. Multiply with black on bare paper is solid ink
/// (the tone goes to black); Screen with black over that ink changes nothing.
#[test]
fn the_brush_blends_on_a_spot_channel_by_its_tone() {
    let mut s = spot_session();
    let multiply = json!({"points": [[10, 10]], "size": 8, "hardness": 1.0, "color": "#000000", "mode": "multiply", "smoothing": 0.0, "seed": 1});
    let preview = crate::brush_cmds::LiveStroke::begin(&s, &multiply).unwrap();
    let shown = preview.doc.channels[0].surface.sample_channel(10, 10, 0);
    s.execute("paint.stroke", multiply).unwrap();
    assert_eq!((chan(&s, 0, 10, 10), chan(&s, 0, 30, 10)), (1.0, 0.0), "Multiply with black lays solid ink");
    assert_eq!(shown, 1.0, "the preview shows the ink the commit lays");
    s.execute("paint.stroke", json!({"points": [[10, 10]], "size": 8, "hardness": 1.0, "color": "#000000", "mode": "screen"})).unwrap();
    assert_eq!(chan(&s, 0, 10, 10), 1.0, "Screen with black keeps the ink");
}
