//! #17807: with Airbrush on, a History Brush press held still keeps restoring the source. The
//! stroke asks the canvas for held time (`LiveRetouch::wants_time`), and each held sample then adds
//! a dab at the pointer, so the restored share keeps rising with hold time. With Airbrush off, and
//! for the other retouching strokes, a held press adds nothing.

use super::super::LiveRetouch;
use super::*;

/// A 100 x 100 white document; its state is the history source; then it is filled blue.
fn document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100, "depth": 8, "mode": "rgb"})).unwrap();
    s.execute("history.newSnapshot", json!({"name": "White"})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
    s
}

fn press(build_up: bool) -> Value {
    json!({"points": [[50, 50]], "size": 40, "hardness": 100, "opacity": 100, "flow": 10, "snapshot": 1, "brush": {"buildUp": build_up}})
}

/// The red channel at the dab centre: it rises as more of the white source is restored over blue.
fn restored(live: &LiveRetouch) -> f32 {
    live.doc.layers[0].surface().unwrap().pixel(50, 50)[0]
}

#[test]
fn a_held_airbrush_press_keeps_restoring_the_source() {
    let s = document();
    let mut live = LiveRetouch::begin(&s, "paint.historyBrush", &press(true)).unwrap();
    assert!(live.wants_time(), "the airbrush stroke asks the canvas for held time");
    let mut shown = vec![restored(&live)];
    // One held sample every 100 ms, as the canvas feeds them.
    for i in 1..=30 {
        let mut held = photocraft_paint::StrokePoint::new(50.0, 50.0, 1.0);
        held.time = f64::from(i) * 100.0;
        live.push(&[held]).unwrap();
        shown.push(restored(&live));
    }
    assert!(shown.windows(2).all(|w| w[1] >= w[0]), "holding never takes restored pixels back: {shown:?}");
    assert!(shown[10] > shown[0], "ten held samples restore more than the press alone: {shown:?}");
    assert!(shown[30] > shown[10], "thirty restore more than ten: {shown:?}");
}

#[test]
fn without_the_airbrush_a_held_press_asks_for_no_time() {
    let s = document();
    let live = LiveRetouch::begin(&s, "paint.historyBrush", &press(false)).unwrap();
    assert!(!live.wants_time());
}

/// Smoothing still catching up with a stopped pointer is not a reason to keep laying dabs: with
/// the Airbrush off, only the build-up interval asks the canvas for held time.
#[test]
fn smoothing_catch_up_alone_does_not_ask_for_held_time() {
    let s = document();
    let mut p = press(false);
    p["points"] = json!([[10, 50], [80, 50]]);
    p["brush"]["smoothing"] = json!({"amount": 0.9, "catchUp": true});
    let live = LiveRetouch::begin(&s, "paint.historyBrush", &p).unwrap();
    assert!(!live.wants_time(), "a stroke without build-up lays no dabs while held");
}

/// A stroke held with the Airbrush on commits the live pixels on release: the points the canvas fed
/// carry times, the command's own points do not, and the two still match.
#[test]
fn a_held_airbrush_stroke_commits_its_live_pixels() {
    let s = document();
    let p = press(true);
    let mut live = LiveRetouch::begin(&s, "paint.historyBrush", &p).unwrap();
    let mut held = photocraft_paint::StrokePoint::new(50.0, 50.0, 1.0);
    held.time = 400.0;
    live.push(&[held]).unwrap();
    let commit = live.into_commit(&s).unwrap();
    // The release sends every fed point, with no times.
    let mut release = p.clone();
    release["points"] = json!([[50, 50], [50, 50]]);
    let (stroke, _) = parse_brush(&s, &release, "paint.historyBrush").unwrap();
    assert!(commit.matches(&s, "paint.historyBrush", &release, &stroke.points), "the held stroke's points match the command's");
}

/// Without Build-up the canvas's timestamps must not switch the walker to speed spacing: with the
/// brush's own spacing off, that would drop the dabs between a fast stroke's ends.
#[test]
fn timestamps_without_build_up_leave_distance_spacing_alone() {
    let s = document();
    let mut p = press(false);
    p["points"] = json!([[10, 50]]);
    p["flow"] = json!(100);
    p["spacing"] = json!(10);
    p["brush"]["spacingEnabled"] = json!(false);
    let mut live = LiveRetouch::begin(&s, "paint.historyBrush", &p).unwrap();
    let mut end = photocraft_paint::StrokePoint::new(90.0, 50.0, 1.0);
    end.time = 8.0;
    live.push(&[end]).unwrap();
    assert!(restored(&live) > 0.5, "the middle of the stroke is restored: {}", restored(&live));
}
