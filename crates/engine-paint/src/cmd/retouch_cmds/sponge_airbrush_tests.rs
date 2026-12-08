//! #12977: with its Airbrush on, the Sponge keeps changing the colour while the pointer is held still (the held
//! point repeats with later times, as the canvas sends it); off, a held pointer adds nothing after the first dab. Each
//! stroke is one "Sponge Tool" history state. A wrong-type `airbrush` is the default, never a panic.

use super::LiveDab;
use crate::Session;
use serde_json::{Value, json};

const SIDE: i32 = 60;
const AT: i32 = SIDE / 2;

/// A document of red 200,40,40.
fn red() -> Session {
    let mut s = crate::session();
    s.execute(
        "file.new",
        json!({"width": SIDE, "height": SIDE, "background": "backgroundColor", "backgroundColor": [200.0 / 255.0, 40.0 / 255.0, 40.0 / 255.0]}),
    )
    .unwrap();
    s
}

/// The pointer held still at the centre for `ms`: the point repeating every 100 ms, with `[x, y, pressure, tiltX,
/// tiltY, rotation, timeMs]` as `paint.stroke` takes it.
fn held(ms: u32) -> Value {
    json!((0..=ms / 100).map(|i| json!([AT, AT, 1.0, 0.0, 0.0, 0.0, f64::from(i * 100)])).collect::<Vec<_>>())
}

/// Desaturate with Vibrance and Flow 10 %, held for `ms`, with `airbrush`; the centre's RGB afterwards (0..255).
fn sponge(airbrush: Value, ms: u32) -> ([f32; 3], Session) {
    let mut s = red();
    let p = json!({"points": held(ms), "size": 40, "hardness": 100, "flow": 10, "mode": "desaturate", "vibrance": true, "airbrush": airbrush});
    s.execute("paint.sponge", p).unwrap();
    let d = s.active().unwrap();
    let px = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(AT, AT);
    ([px[0] * 255.0, px[1] * 255.0, px[2] * 255.0], s)
}

#[test]
fn a_held_airbrush_keeps_desaturating_and_without_it_nothing_builds_up() {
    let (one_dab, _) = sponge(json!(false), 0);
    let (held_off, _) = sponge(json!(false), 3000);
    let (held_on, _) = sponge(json!(true), 3000);
    assert!(one_dab[0] < 200.0, "one dab desaturates a little: {one_dab:?}");
    assert!((held_off[0] - one_dab[0]).abs() < 0.5, "Airbrush off: holding adds nothing after the first dab ({held_off:?} vs {one_dab:?})");
    assert!(held_on[0] < one_dab[0] - 10.0, "Airbrush on: 3 s held is clearly below one dab ({held_on:?} vs {one_dab:?})");
    assert!(held_on[0] - held_on[1] < one_dab[0] - one_dab[1], "and closer to grey: {held_on:?}");
    let (held_longer, _) = sponge(json!(true), 1000);
    assert!(held_longer[0] > held_on[0], "a shorter hold builds up less ({held_longer:?} vs {held_on:?})");
}

#[test]
fn a_held_stroke_is_one_sponge_tool_state_with_the_airbrush_on_or_off() {
    for airbrush in [false, true] {
        let mut s = red();
        let before = s.active().unwrap().history.past_len();
        s.execute("paint.sponge", json!({"points": held(3000), "size": 40, "flow": 10, "airbrush": airbrush})).unwrap();
        let h = &s.active().unwrap().history;
        assert_eq!((h.past_len(), h.undo_label()), (before + 1, Some("Sponge Tool")), "airbrush {airbrush}");
    }
}

#[test]
fn a_wrong_or_missing_airbrush_is_off() {
    let (off, _) = sponge(json!(false), 3000);
    for bad in [json!("yes"), json!(1), Value::Null] {
        let (got, _) = sponge(bad.clone(), 3000);
        assert_eq!(got, off, "airbrush {bad}: as off");
    }
}

#[test]
fn only_the_sponge_with_its_airbrush_on_wants_time() {
    let p = |airbrush: bool| json!({"points": [[AT, AT]], "size": 40, "airbrush": airbrush});
    let s = red();
    assert!(LiveDab::begin(&s, "paint.sponge", &p(true)).unwrap().wants_time(), "Sponge, Airbrush on");
    assert!(!LiveDab::begin(&s, "paint.sponge", &p(false)).unwrap().wants_time(), "Sponge, Airbrush off");
    assert!(!LiveDab::begin(&s, "paint.dodge", &p(true)).unwrap().wants_time(), "another tool ignores the parameter");
}

/// The live preview of a held Airbrush stroke builds up as the command does: the held points' times reach it, so the
/// preview shows what the release lays down.
#[test]
fn the_live_preview_of_a_held_airbrush_stroke_builds_up_as_the_command_does() {
    let points: Vec<Vec<f64>> = serde_json::from_value(held(3000)).unwrap();
    let opts = |pts: &[Vec<f64>]| json!({"points": pts, "size": 40, "hardness": 100, "flow": 10, "mode": "desaturate", "vibrance": true, "airbrush": true});
    let s = red();
    let mut live = LiveDab::begin(&s, "paint.sponge", &opts(&points[..1])).unwrap();
    let rest: Vec<photocraft_paint::StrokePoint> =
        points[1..].iter().map(|q| photocraft_paint::StrokePoint { time: q[6], ..photocraft_paint::StrokePoint::new(q[0], q[1], 1.0) }).collect();
    live.push(&rest).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let shown = live.doc.layer(id).unwrap().surface().unwrap().rgba(AT, AT)[0] * 255.0;
    let (committed, _) = sponge(json!(true), 3000);
    let (one_dab, _) = sponge(json!(false), 0);
    assert!(shown < one_dab[0] - 10.0, "the preview built up while held: {shown} vs one dab {}", one_dab[0]);
    assert!((shown - committed[0]).abs() < 1.0, "the preview shows the committed result: {shown} vs {}", committed[0]);
}
