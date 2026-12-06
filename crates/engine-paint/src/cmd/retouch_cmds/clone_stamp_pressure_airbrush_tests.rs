//! #16471: the Clone Stamp paints with its brush's Pressure for Size, Pressure for Opacity and
//! Airbrush, the three toggles its options bar shows. Pressure for Size shrinks the tip with a
//! light pen, Pressure for Opacity fades the paint, and Airbrush builds paint up while the pen is
//! held still: a stroke's points carry their time (`[x,y,pressure,tiltX,tiltY,rotation,timeMs]`,
//! as `paint.stroke` takes them), and only an Airbrush Clone Stamp reads it. Without Airbrush the
//! times are ignored, as before.

use super::*;
use crate::retouch_cmds::LiveRetouchExt;

/// A 64 x 64 white document with a black square at 4..28 as the clone source; the strokes paint
/// around 44,44, which samples that square (offset -32,-32).
fn document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 24, "height": 24})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#000000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s
}

fn set_brush(s: &mut Session, brush: Value) {
    s.execute("tools.setBrush", json!({ "brush": brush })).unwrap();
}

/// A Clone Stamp stroke through `points` with a 16 px hard tip.
fn stroke(points: Value, flow: u32) -> Value {
    json!({"points": points, "offset": [-32, -32], "size": 16, "hardness": 100, "flow": flow})
}

/// The red channel of the Background at (`x`, `y`), 0..1 (1 is the white ground).
fn red(s: &Session, x: i32, y: i32) -> f32 {
    s.active().unwrap().doc.layers[0].surface().unwrap().rgba(x, y)[0]
}

/// The pixels of the Background's lower right quarter (past the source square) darker than white:
/// the area the stroke painted.
fn painted(s: &Session) -> usize {
    (32..64).flat_map(|y| (32..64).map(move |x| (x, y))).filter(|&(x, y)| red(s, x, y) < 0.999).count()
}

/// One stroke on a fresh document with `brush` set first.
fn run(brush: Value, p: Value) -> Session {
    let mut s = document();
    set_brush(&mut s, brush);
    s.execute("paint.cloneStamp", p).unwrap();
    s
}

/// A short light-pen stroke, pressure 0.25.
fn light() -> Value {
    json!([[40, 44, 0.25], [48, 44, 0.25]])
}

#[test]
fn pressure_for_size_shrinks_a_light_pen_stroke() {
    let off = painted(&run(json!({"pressureSize": false}), stroke(light(), 100)));
    let on = painted(&run(json!({"pressureSize": true}), stroke(light(), 100)));
    assert!(off > 0, "pressure_for_size_shrinks_a_light_pen_stroke: the stroke paints");
    assert!(on * 3 < off, "pressure_for_size_shrinks_a_light_pen_stroke: a quarter-pressure tip covers far less ({on} vs {off} px)");
}

#[test]
fn pressure_for_opacity_fades_a_light_pen_stroke() {
    let off = red(&run(json!({"pressureOpacity": false}), stroke(light(), 100)), 44, 44);
    let on = red(&run(json!({"pressureOpacity": true}), stroke(light(), 100)), 44, 44);
    assert!(off < 0.01, "pressure_for_opacity_fades_a_light_pen_stroke: at full opacity the source's black is copied ({off})");
    assert!(on > 0.5, "pressure_for_opacity_fades_a_light_pen_stroke: a quarter-pressure stroke leaves most of the white ({on})");
}

/// A press held still for a second at 44,44: the same point twice, 0 and 1000 ms into the stroke.
fn held() -> Value {
    json!([[44, 44, 1, 0, 0, 0, 0], [44, 44, 1, 0, 0, 0, 1000]])
}

#[test]
fn airbrush_builds_up_while_the_pen_is_held() {
    let quick = red(&run(json!({"buildUp": true}), stroke(json!([[44, 44, 1, 0, 0, 0, 0]]), 10)), 44, 44);
    let long = red(&run(json!({"buildUp": true}), stroke(held(), 10)), 44, 44);
    assert!(quick > 0.7, "airbrush_builds_up_while_the_pen_is_held: a tap at 10 % flow paints a thin layer ({quick})");
    assert!(
        long < 0.5,
        "airbrush_builds_up_while_the_pen_is_held: a second's hold at the default 10 dabs a second builds the paint up past half the source's black ({long})"
    );
}

#[test]
fn without_airbrush_a_held_pen_paints_as_before() {
    let untimed = run(json!({"buildUp": false}), stroke(json!([[44, 44, 1], [44, 44, 1]]), 10));
    let timed = run(json!({"buildUp": false}), stroke(held(), 10));
    let at = |s: &Session| (0..64).flat_map(|y| (0..64).map(move |x| (x, y))).map(|(x, y)| red(s, x, y)).collect::<Vec<_>>();
    assert_eq!(at(&untimed), at(&timed), "without_airbrush_a_held_pen_paints_as_before: point times change nothing");
    assert!(red(&timed, 44, 44) > 0.7, "without_airbrush_a_held_pen_paints_as_before: still a thin layer at 10 % flow");
}

#[test]
fn a_live_airbrush_stroke_commits_its_own_pixels() {
    let mut s = document();
    set_brush(&mut s, json!({"buildUp": true}));
    let p = stroke(held(), 10);
    let mut start = p.clone();
    start["points"] = json!([[44, 44, 1, 0, 0, 0, 0]]);
    let mut live = LiveRetouch::begin(&s, "paint.cloneStamp", &start).unwrap();
    assert!(live.wants_time(), "a_live_airbrush_stroke_commits_its_own_pixels: an Airbrush Clone Stamp wants the held pointer's time");
    let mut q = StrokePoint::new(44.0, 44.0, 1.0);
    q.time = 1000.0;
    live.push(&[q]).unwrap();
    s.offer_live_retouch(live).unwrap();
    let r = s.execute("paint.cloneStamp", p).unwrap();
    assert_eq!(r["fromLive"], json!(true), "a_live_airbrush_stroke_commits_its_own_pixels: the commit takes the live pixels: {r}");
    assert!(red(&s, 44, 44) < 0.5, "a_live_airbrush_stroke_commits_its_own_pixels: the held second built up");
}

#[test]
fn only_an_airbrush_clone_stamp_wants_time() {
    let mut s = document();
    let p = stroke(json!([[44, 44, 1]]), 10);
    assert!(!LiveRetouch::begin(&s, "paint.cloneStamp", &p).unwrap().wants_time(), "only_an_airbrush_clone_stamp_wants_time: Airbrush off");
    set_brush(&mut s, json!({"buildUp": true}));
    assert!(!LiveRetouch::begin(&s, "paint.healingBrush", &p).unwrap().wants_time(), "only_an_airbrush_clone_stamp_wants_time: not the Healing Brush");
}

#[test]
fn hostile_point_times_are_errors_or_harmless() {
    for t in [json!(-1e300), json!(1e300), json!("x"), json!(null)] {
        let mut s = document();
        set_brush(&mut s, json!({"buildUp": true}));
        let _ = s.execute("paint.cloneStamp", stroke(json!([[44, 44, 1, 0, 0, 0, 0], [44, 44, 1, 0, 0, 0, t]]), 10));
    }
}
