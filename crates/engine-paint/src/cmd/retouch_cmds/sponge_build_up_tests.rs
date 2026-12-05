//! One Sponge stroke stops at a limit, as in the reference (#12974): going over the same spot
//! again and again inside a stroke doesn't keep draining the colour, while separate strokes stack.
//! The measured red is the only colour whose limit was measured.

use super::LiveDab;
use crate::Session;
use serde_json::{Value, json};

/// Measured in the reference: the R channel of red 200,40,40 at the middle of the stroke, for
/// Flow 10, 50 and 100 %: one click, one straight drag, 8 back-and-forth passes.
const REFERENCE: [(u32, [f32; 3]); 3] = [(10, [199.0, 195.0, 176.0]), (50, [193.0, 180.0, 166.0]), (100, [187.0, 171.0, 166.0])];

fn red_doc() -> Session {
    let mut s = crate::session();
    s.execute(
        "file.new",
        json!({"width": 140, "height": 60, "depth": 8, "background": "backgroundColor", "backgroundColor": [0.7843137, 0.15686275, 0.15686275]}),
    )
    .unwrap();
    s.tools.brush.smoothing.enabled = false;
    s
}

fn red(s: &Session, x: i32) -> f32 {
    let d = s.active().unwrap();
    (d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, 30)[0] * 255.0).round()
}

fn stroke(points: &[[i32; 2]], flow: u32) -> Value {
    json!({"points": points, "size": 40, "hardness": 100, "spacing": 25, "flow": flow})
}

/// The stroke's points: a click at the middle, a straight drag across it, or `passes` passes
/// back and forth over the same stretch.
fn path(kind: usize) -> Vec<[i32; 2]> {
    match kind {
        0 => vec![[70, 30]],
        1 => vec![[20, 30], [120, 30]],
        _ => (0..9).map(|i| [if i % 2 == 0 { 20 } else { 120 }, 30]).collect(),
    }
}

#[test]
fn one_stroke_stops_at_the_measured_limit() {
    for (flow, want) in REFERENCE {
        for (kind, what) in ["click", "straight drag", "8 passes"].into_iter().enumerate() {
            let mut s = red_doc();
            s.execute("paint.sponge", stroke(&path(kind), flow)).unwrap();
            let got = red(&s, 70);
            assert!((got - want[kind]).abs() <= 3.0, "Flow {flow} %, {what}: R {got}, expected {} (±3)", want[kind]);
        }
    }
}

#[test]
fn more_passes_in_one_stroke_stop_draining_but_separate_strokes_stack() {
    let mut s = red_doc();
    let more: Vec<[i32; 2]> = (0..31).map(|i| [if i % 2 == 0 { 20 } else { 120 }, 30]).collect();
    s.execute("paint.sponge", stroke(&path(2), 100)).unwrap();
    let eight = red(&s, 70);
    let mut t = red_doc();
    t.execute("paint.sponge", stroke(&more, 100)).unwrap();
    assert!(red(&t, 70) >= eight - 1.0, "30 passes in one stroke: {} against 8 passes: {eight}", red(&t, 70));
    // A second stroke builds on the first.
    let before = s.active().unwrap().history.past_len();
    s.execute("paint.sponge", stroke(&path(2), 100)).unwrap();
    assert!(red(&s, 70) < eight - 5.0, "a second stroke stacks: {} after {eight}", red(&s, 70));
    let h = &s.active().unwrap().history;
    assert_eq!((h.past_len(), h.undo_label()), (before + 1, Some("Sponge Tool")));
}

#[test]
fn live_sponge_build_up_matches_the_commit() {
    let mut s = red_doc();
    let all = path(2);
    let opts = |p: &[[i32; 2]]| stroke(p, 50);
    let mut live = LiveDab::begin(&s, "paint.sponge", &opts(&all[..1])).unwrap();
    live.push(&all[1..].iter().map(|q| photocraft_paint::StrokePoint::new(f64::from(q[0]), f64::from(q[1]), 1.0)).collect::<Vec<_>>()).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let shown = live.doc.layer(id).unwrap().surface().unwrap().rgba(70, 30);
    s.execute("paint.sponge", opts(&all)).unwrap();
    let d = s.active().unwrap();
    let committed = d.doc.layer(id).unwrap().surface().unwrap().rgba(70, 30);
    assert_ne!(committed[0], 200.0 / 255.0, "the stroke sponged the red");
    assert_eq!(shown, committed, "live against commit");
}
