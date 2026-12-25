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

/// The measured setup: 40 px hard tip, Flow 10, Opacity 100, spacing 25 %.
fn press(build_up: bool) -> Value {
    json!({"points": [[50, 50]], "size": 40, "hardness": 100, "opacity": 100, "flow": 10, "spacing": 25, "snapshot": 1, "brush": {"buildUp": build_up}})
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

/// Feeds held samples at `at` every `step` ms after `from` up to `to` ms, as the canvas's hold
/// repeat does.
fn hold(live: &mut LiveRetouch, at: (f64, f64), from: u32, to: u32, step: u32) {
    for t in (from + step..=to).step_by(step as usize) {
        let mut held = photocraft_paint::StrokePoint::new(at.0, at.1, 1.0);
        held.time = f64::from(t);
        live.push(&[held]).unwrap();
    }
}

/// The red channel at `(x, y)` in 0-255.
fn red_at(live: &LiveRetouch, x: i32, y: i32) -> f32 {
    live.doc.layers[0].surface().unwrap().pixel(x, y)[0] * 255.0
}

/// The reference application, Flow 10, 40 px hard tip, Opacity 100 (R at the dab centre): click 50,
/// 1 s 177, 2 s 228, 4 s 252. Each timed dab restores a tenth of what is still missing.
#[test]
fn a_held_press_follows_the_measured_build_up() {
    let s = document();
    let mut live = LiveRetouch::begin(&s, "paint.historyBrush", &press(true)).unwrap();
    let click = red_at(&live, 50, 50);
    hold(&mut live, (50.0, 50.0), 0, 1000, 20);
    let one = red_at(&live, 50, 50);
    hold(&mut live, (50.0, 50.0), 1000, 2000, 20);
    let two = red_at(&live, 50, 50);
    hold(&mut live, (50.0, 50.0), 2000, 4000, 20);
    let four = red_at(&live, 50, 50);
    assert!((40.0..=60.0).contains(&click), "a click restores about 50: {click}");
    assert!((168.0..=188.0).contains(&one), "a 1 s hold restores about 177: {one}");
    assert!((220.0..=236.0).contains(&two), "a 2 s hold restores about 228: {two}");
    assert!((245.0..=255.0).contains(&four) && four > two, "a 4 s hold restores about 252: {four}");
}

/// The dabs come from the clock (10 a second), not from how often the canvas sends the held point.
#[test]
fn the_build_up_follows_hold_time_not_sample_count() {
    let s = document();
    let mut every_frame = LiveRetouch::begin(&s, "paint.historyBrush", &press(true)).unwrap();
    hold(&mut every_frame, (50.0, 50.0), 0, 1000, 16);
    let mut every_tenth = LiveRetouch::begin(&s, "paint.historyBrush", &press(true)).unwrap();
    hold(&mut every_tenth, (50.0, 50.0), 0, 1000, 100);
    let (a, b) = (red_at(&every_frame, 50, 50), red_at(&every_tenth, 50, 50));
    assert!((a - b).abs() <= 8.0, "the same hold time restores the same share: {a} vs {b}");
}

/// The hold rate is independent of tip size and spacing.
#[test]
fn a_bigger_widely_spaced_tip_builds_up_at_the_same_rate() {
    let s = document();
    let mut small = LiveRetouch::begin(&s, "paint.historyBrush", &press(true)).unwrap();
    hold(&mut small, (50.0, 50.0), 0, 1000, 20);
    let mut p = press(true);
    p["size"] = json!(80);
    p["spacing"] = json!(150);
    let mut big = LiveRetouch::begin(&s, "paint.historyBrush", &p).unwrap();
    hold(&mut big, (50.0, 50.0), 0, 1000, 20);
    let (a, b) = (red_at(&small, 50, 50), red_at(&big, 50, 50));
    assert!((a - b).abs() <= 12.0, "tip size and spacing do not change the hold rate: {a} vs {b}");
}

/// Flow 10, Opacity 50, 4 s: the reference stops at 128 (255 x 50 %).
#[test]
fn the_build_up_never_passes_opacity() {
    let s = document();
    let mut p = press(true);
    p["opacity"] = json!(50);
    let mut live = LiveRetouch::begin(&s, "paint.historyBrush", &p).unwrap();
    hold(&mut live, (50.0, 50.0), 0, 4000, 20);
    let r = red_at(&live, 50, 50);
    assert!((118.0..=129.0).contains(&r), "a 4 s hold at Opacity 50 stops at about 128: {r}");
}

/// Airbrush off: holding still adds nothing after the press (the reference: 26 at Flow 10 for a
/// click and for a 1 s hold).
#[test]
fn without_the_airbrush_a_held_press_restores_no_more_than_the_click() {
    let s = document();
    let mut live = LiveRetouch::begin(&s, "paint.historyBrush", &press(false)).unwrap();
    let click = red_at(&live, 50, 50);
    hold(&mut live, (50.0, 50.0), 0, 1000, 20);
    let held = red_at(&live, 50, 50);
    assert!((20.0..=32.0).contains(&click), "a click restores about 26: {click}");
    assert!((held - click).abs() < 0.5, "a held press adds nothing: {click} -> {held}");
}

/// Moving and then holding still builds up where the pointer rests; the path keeps its spacing
/// dabs only. Smoothing is off: with it the brush still catches up with the pointer after the move,
/// and the Airbrush lays its timed dabs where the brush is on the way.
#[test]
fn moving_then_holding_builds_up_at_the_rest_point() {
    let s = document();
    let stroke = |held_until: u32| {
        let mut p = press(true);
        p["points"] = json!([[10, 50]]);
        p["smoothing"] = json!(false);
        let mut live = LiveRetouch::begin(&s, "paint.historyBrush", &p).unwrap();
        let mut moved = photocraft_paint::StrokePoint::new(90.0, 50.0, 1.0);
        moved.time = 40.0;
        live.push(&[moved]).unwrap();
        hold(&mut live, (90.0, 50.0), 40, held_until, 20);
        (red_at(&live, 50, 50), red_at(&live, 90, 50))
    };
    // One held sample 20 ms after the move, before the next timed dab is due: the path is laid.
    let (path_moved, rest_moved) = stroke(60);
    let (path_held, rest_held) = stroke(1540);
    assert!((path_held - path_moved).abs() < 0.5, "holding adds nothing along the path: {path_moved} -> {path_held}");
    assert!(rest_held > rest_moved + 80.0, "the rest point builds up: {rest_moved} -> {rest_held}");
}
