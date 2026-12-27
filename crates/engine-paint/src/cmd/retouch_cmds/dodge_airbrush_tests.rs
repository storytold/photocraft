//! #12682: with the Dodge tool's Airbrush toggle on - the brush's Build-up, which its options bar
//! now offers - a pointer held still over one spot keeps laying dabs, and those dabs lighten past
//! the stroke's limit (one dab at 100 % Exposure, #12681). With it off, a pointer held still adds
//! nothing; a drag builds up to the limit either way (`dodge_build_up_tests`).
//!
//! The reference application's measured pixels (132 held off, 179 held for 3 s) are pinned in one
//! test (#17182). The others pin the order the issue describes - more held time is strictly lighter,
//! the build-up never lightens past white, and off a hold stays one dab - and that the other
//! retouching tools, except Burn (#12665, `burn_airbrush_tests`), take none of it.

use serde_json::{Value, json};

use super::*;

/// A 60 x 40 8-bit RGB document of grey 128, the reference's test step.
fn grey() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "depth": 8, "mode": "rgb"})).unwrap();
    s.edit("grey", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let mut data = Vec::new();
        for _y in b.y0..b.y1 {
            for _x in b.x0..b.x1 {
                data.extend(photocraft_raster::from_rgba(&fmt, [0.5, 0.5, 0.5, 1.0]));
            }
        }
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    s
}

/// Turn the brush's Airbrush build-up on or off, at the Brush tool's rate: ten dabs a second (this
/// issue leaves the rate not measured and says to keep the Brush's own).
fn airbrush(s: &mut Session, on: bool) {
    s.execute("tools.setBrush", json!({"buildUp": on})).unwrap();
    assert_eq!(s.tools.brush.build_up, on, "the session brush took Build-up");
}

/// A press at (30, 20) plus `holds` repeats of that point, each 100 ms after the last: the points a
/// held pointer sends, with the times the canvas records with them. One 100 ms step is one airbrush
/// dab at the rate above, so `holds` is how many dabs the hold adds.
fn held_points(holds: usize) -> Vec<Value> {
    (0..=holds).map(|k| json!([30.0, 20.0, 1.0, 0.0, 0.0, 0.0, k as f64 * 100.0])).collect()
}

/// The same press and time as a drag: `steps` points 6 px apart, one 100 ms after the other, so the
/// pointer never stands still and the airbrush steps fall along the path.
fn moving_points(steps: usize) -> Vec<Value> {
    (0..=steps).map(|k| json!([12.0 + 6.0 * k as f64, 20.0, 1.0, 0.0, 0.0, 0.0, k as f64 * 100.0])).collect()
}

/// The Dodge params for `points`: the issue's fixture (40 px hard tip, Exposure `exposure`,
/// Midtones, Protect Tones on).
fn dodge(points: &[Value], exposure: f64) -> Value {
    json!({"points": points, "size": 40, "hardness": 100, "exposure": exposure, "range": "midtones", "protectTones": true})
}

/// The active layer's pixel at (x, y), in 8-bit RGB.
fn rgb_at(s: &Session, x: i32, y: i32) -> [i32; 3] {
    let d = s.active().unwrap();
    let c = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y);
    [0, 1, 2].map(|i| (c[i] * 255.0).round() as i32)
}

/// The centre pixel of a Dodge stroke of `points` with Build-up `on`.
fn dodged(on: bool, points: &[Value], exposure: f64) -> [i32; 3] {
    let mut s = grey();
    airbrush(&mut s, on);
    s.execute("paint.dodge", dodge(points, exposure)).unwrap();
    rgb_at(&s, 30, 20)
}

/// The grey of that pixel.
fn grey_dodged(on: bool, points: &[Value], exposure: f64) -> i32 {
    dodged(on, points, exposure)[0]
}

/// The same params with 10 % Smoothing - what `paint_mouse::first_smoothing` puts on a tool's
/// starting brush, so this is what a real held Dodge pointer runs through: while the smoother
/// catches up, the positions of a held spot are not bit-identical.
fn smoothed(mut p: Value) -> Value {
    p["smoothing"] = json!(10.0);
    p
}

/// The centre pixel of a stroke with the tool's own Smoothing on.
fn grey_smoothed(on: bool, points: &[Value], exposure: f64) -> i32 {
    let mut s = grey();
    airbrush(&mut s, on);
    s.execute("paint.dodge", smoothed(dodge(points, exposure))).unwrap();
    rgb_at(&s, 30, 20)[0]
}

#[test]
fn a_held_airbrush_dodge_builds_up_under_the_tool_s_own_smoothing() {
    // The Dodge tool's starting brush has Smoothing at 10 %, so the held dabs land a fraction of a
    // pixel apart: the build-up has to follow the spot, not exact coordinates.
    let each: Vec<i32> = (0..=6).map(|holds| grey_smoothed(true, &held_points(holds), 50.0)).collect();
    for pair in each.windows(2) {
        assert!(pair[1] > pair[0], "held dabs keep lightening with the bar's own 10 % Smoothing: {each:?}");
    }
    assert!(each.last().unwrap() <= &255, "{each:?}");
}

#[test]
fn a_smoothed_held_stroke_stays_one_pass_with_airbrush_off() {
    let one = grey_smoothed(false, &held_points(0), 50.0);
    for holds in [4, 16] {
        assert_eq!(grey_smoothed(false, &held_points(holds), 50.0), one, "off, {holds} smoothed repeats add nothing: {one}");
    }
    // And a smoothed drag tones too.
    let mut s = grey();
    airbrush(&mut s, false);
    s.execute("paint.dodge", smoothed(dodge(&moving_points(8), 50.0))).unwrap();
    assert!(rgb_at(&s, 30, 20)[0] > 128, "the drag tones the spot it crosses");
}

#[test]
fn only_dodge_and_burn_ask_the_canvas_to_repeat_a_held_point() {
    // `wants_time` is the canvas's whole signal for "keep this stroke's clock running", and the same
    // live-stroke type backs the Color Replacement, Background Eraser and impressionist Pattern
    // Stamp previews, which build their own effect on it. None of them asks, even with Build-up on
    // in the brush.
    let mut s = grey();
    airbrush(&mut s, true);
    for cmd in ["paint.dodge", "paint.burn", "paint.sponge", "paint.blur", "paint.sharpen", "paint.smudge"] {
        let live = LiveDab::begin(&s, cmd, &dodge(&held_points(0), 50.0)).unwrap_or_else(|e| panic!("{cmd}: {e}"));
        assert_eq!(live.wants_time(), matches!(cmd, "paint.dodge" | "paint.burn"), "{cmd} with Build-up on");
    }
    let id = s.active().unwrap().active_layer.unwrap();
    let stroke = Stroke { brush: (*s.tools.brush).clone(), points: vec![StrokePoint::new(30.0, 20.0, 1.0)] };
    for cmd in ["paint.colorReplacement", "paint.backgroundEraser", "paint.patternStamp"] {
        let live = LiveDab::with_effect(&s, cmd, &json!({"target": "pixels"}), stroke.clone(), Some(id), 0, |_| -> DabEffect { Box::new(|_, _| {}) })
            .unwrap_or_else(|e| panic!("{cmd}: {e}"));
        assert!(!live.wants_time(), "{cmd} with Build-up on still asks the canvas for no held repeat");
    }
}

/// A drag of `steps` points 6 px apart, then `holds` repeats of the last point 100 ms apart: what
/// a pointer that moved and then stopped does, with the tool's own Smoothing still catching up.
fn drag_then_hold(steps: usize, holds: usize) -> Vec<Value> {
    let mut pts = moving_points(steps);
    let (x, y) = (12.0 + 6.0 * steps as f64, 20.0);
    for k in 1..=holds {
        pts.push(json!([x, y, 1.0, 0.0, 0.0, 0.0, (steps + k) as f64 * 100.0]));
    }
    pts
}

#[test]
fn a_hold_after_a_drag_builds_up_under_the_tool_s_own_smoothing() {
    // The pointer stops at one spot after a drag while its Smoothing is still catching up, so the
    // held dabs land a fraction of a pixel apart: each of them is still a dab on the spot the
    // pointer is holding. (Exposure 10 %, the issue's fixture: at 50 % the curve is already at its
    // ceiling after three passes and the steps round away.)
    let each: Vec<i32> = [0usize, 2, 4, 6, 8].map(|holds| grey_smoothed(true, &drag_then_hold(6, holds), 10.0)).to_vec();
    for pair in each.windows(2) {
        assert!(pair[1] > pair[0], "the hold after a drag keeps lightening: {each:?}");
    }
    // The same hold with the toggle off stays where the drag left it.
    let off: Vec<i32> = [0usize, 8].map(|holds| grey_smoothed(false, &drag_then_hold(6, holds), 10.0)).to_vec();
    assert_eq!(off[0], off[1], "off, the hold after the drag adds nothing: {off:?}");
}

#[test]
fn a_held_airbrush_dodge_passes_the_stroke_limit_and_a_drag_over_it_keeps_that() {
    // Without Airbrush a stroke ends at what one dab at 100 % Exposure does (#12681). The dabs the
    // airbrush's clock lays while the pointer is held go on past that, and dragging over the spot
    // again in the same stroke doesn't pull it back to the limit.
    let limit = grey_dodged(false, &held_points(0), 100.0);
    let held = held_points(12);
    let held_grey = grey_dodged(true, &held, 50.0);
    assert!(held_grey > limit, "the hold passes the limit: {held_grey}, {limit}");
    let over: Vec<Value> = held.into_iter().chain([json!([54.0, 20.0, 1.0, 0.0, 0.0, 0.0, 1200.0]), json!([6.0, 20.0, 1.0, 0.0, 0.0, 0.0, 1200.0])]).collect();
    assert!(grey_dodged(true, &over, 50.0) >= held_grey, "a drag over the held spot takes nothing back");
}

#[test]
fn airbrush_on_deposits_at_its_timed_dabs_along_a_drag_too() {
    // The airbrush's clock also runs along a drag whose points carry times: its dabs come on top of
    // the ones spacing lays.
    let (off4, on4, on8) =
        (grey_smoothed(false, &moving_points(4), 10.0), grey_smoothed(true, &moving_points(4), 10.0), grey_smoothed(true, &moving_points(8), 10.0));
    assert!(off4 > 128, "the drag tones the spot it crosses: {off4}");
    assert!(on4 > off4 && on8 > on4, "on, each further dab adds its deposit: {off4} -> {on4} -> {on8}");
}

#[test]
fn a_click_and_an_untimed_drag_tone_the_same_with_airbrush_on_or_off() {
    // In the reference a click on grey 128 at Exposure 10 % gives the same grey with the toggle on
    // or off, and so does a quick drag: only the dabs the airbrush's clock lays pass the stroke's
    // cap, not the doubled first dab of a click or the dabs spacing lays along a drag.
    assert_eq!(grey_dodged(true, &held_points(0), 10.0), grey_dodged(false, &held_points(0), 10.0), "a click");
    let drag: Vec<Value> = (0..=8).map(|k| json!([12.0 + 6.0 * k as f64, 20.0, 1.0])).collect();
    assert_eq!(grey_dodged(true, &drag, 10.0), grey_dodged(false, &drag, 10.0), "a drag whose points carry no times");
}

#[test]
fn a_held_airbrush_dodge_keeps_lightening() {
    // Held longer is strictly lighter, one airbrush dab at a time.
    let steps: Vec<i32> = (0..=6).map(|holds| grey_dodged(true, &held_points(holds), 50.0)).collect();
    for pair in steps.windows(2) {
        assert!(pair[1] > pair[0], "held dabs keep lightening, step {pair:?}");
    }
    // The same at the issue's Exposure 10 %: more hold, more lightening, never less.
    let soft: Vec<i32> = (0..=6).map(|holds| grey_dodged(true, &held_points(holds), 10.0)).collect();
    for pair in soft.windows(2) {
        assert!(pair[1] >= pair[0], "never darker as the hold grows, step {pair:?}");
    }
    assert!(soft.last().unwrap() > soft.first().unwrap(), "{soft:?}");
}

#[test]
fn a_three_second_hold_gives_the_measured_grey() {
    // #17182: measured in the reference with this tip on grey 128 at Exposure 10 %.
    let (off, on) = (grey_dodged(false, &held_points(30), 10.0), grey_dodged(true, &held_points(30), 10.0));
    assert!((off - 132).abs() <= 1, "off: {off}, measured 132");
    assert!((on - 179).abs() <= 2, "on: {on}, measured 179");
    assert!(grey_dodged(true, &held_points(80), 10.0) > on, "a longer hold goes further");
}

#[test]
fn airbrush_repeats_lighten_past_one_dab() {
    // With Build-up off a held pointer gives one dab, the same as this single press. The held repeats go past it, which is the whole point of the toggle.
    let one_pass = grey_dodged(false, &held_points(0), 50.0);
    let held_once = grey_dodged(true, &held_points(1), 50.0);
    let held_long = grey_dodged(true, &held_points(6), 50.0);
    assert!(held_once > one_pass, "the repeats go past one dab: {one_pass} -> {held_once}");
    assert!(held_long > held_once, "and keep going: {held_once} -> {held_long}");
    assert_eq!(grey_dodged(false, &held_points(6), 50.0), one_pass, "off, the same points stay at one dab");
}

#[test]
fn airbrush_off_a_held_pointer_adds_nothing_after_the_first_dab() {
    // Repeating the same point in one stroke tones it no further, however long the hold: that is
    // one dab, and only a drag builds up (#12681).
    let first = grey_dodged(false, &held_points(0), 50.0);
    for holds in [1, 8, 40] {
        assert_eq!(grey_dodged(false, &held_points(holds), 50.0), first, "off, {holds} repeats add nothing");
    }
    // A second stroke does build on the first, on or off.
    let mut s = grey();
    airbrush(&mut s, false);
    s.execute("paint.dodge", dodge(&held_points(0), 50.0)).unwrap();
    let (after_one, after_two) = (rgb_at(&s, 30, 20)[0], {
        s.execute("paint.dodge", dodge(&held_points(0), 50.0)).unwrap();
        rgb_at(&s, 30, 20)[0]
    });
    assert_eq!(after_one, first, "the first stroke is one dab");
    assert!(after_two > after_one, "a second stroke builds on the first: {after_one} -> {after_two}");
}

#[test]
fn the_build_up_never_lightens_past_white_and_its_steps_shrink() {
    let long = dodged(true, &held_points(400), 50.0);
    assert!(long.iter().all(|&c| c <= 255), "a 40 s hold stays inside the tone curve: {long:?}");
    assert!(long.iter().all(|&c| c >= 0), "{long:?}");
    let mid = grey_dodged(true, &held_points(60), 50.0);
    assert!(mid <= long[0], "the hold climbs towards its ceiling, never over it: {mid} -> {long:?}");
    // Protect Tones guards the highlights, so each further dab moves the spot less: all
    // that the last 34 s of the hold add is no more than one early dab.
    let (first, early) = (grey_dodged(true, &held_points(1), 50.0), grey_dodged(true, &held_points(2), 50.0));
    assert!(first > 128, "the hold does lighten: {first}");
    assert!(early - first >= 0 && long[0] - mid <= early - first, "the steps shrink: +{} early, +{} late", early - first, long[0] - mid);
    // And a grey stays neutral: the build-up lightens, it does not tint.
    assert!(long[0] == long[1] && long[1] == long[2], "grey 128 stays a grey: {long:?}");
}

#[test]
fn a_held_highlights_dodge_does_not_darken_a_colour() {
    // #12680: Protect Tones scales a colour pushed above white back, which must not add up over a hold.
    let mut s = grey();
    airbrush(&mut s, true);
    s.execute("edit.fill", json!({"contents": "color", "color": "#dcaa8c"})).unwrap();
    let mut p = dodge(&held_points(20), 50.0);
    p["range"] = json!("highlights");
    s.execute("paint.dodge", p).unwrap();
    let c = rgb_at(&s, 30, 20);
    assert!(c[0] == 255 && c[1] >= 170 && c[2] >= 140, "220,170,140 held became {c:?}");
}

#[test]
fn a_held_highlights_dodge_darkens_no_further_than_one_full_dab() {
    // #12680: one dab at 100 % leaves this colour's green and blue below where they were, so the
    // hold may take them that far and no further, in the core and on a soft tip's edge.
    let filled = || {
        let mut s = grey();
        s.execute("edit.fill", json!({"contents": "color", "color": "#e6331a"})).unwrap();
        s
    };
    let highlights = |mut p: Value| {
        p["range"] = json!("highlights");
        p
    };
    let mut s = filled();
    let from = rgb_at(&s, 30, 20);
    s.execute("paint.dodge", highlights(dodge(&held_points(0), 100.0))).unwrap();
    let floor = rgb_at(&s, 30, 20);
    assert!(floor[1] < from[1] && floor[2] < from[2], "{from:?} -> {floor:?}");

    let held = |params: Value, x: i32| {
        let mut s = filled();
        airbrush(&mut s, true);
        s.execute("paint.dodge", highlights(params)).unwrap();
        rgb_at(&s, x, 20)
    };
    assert_eq!(held(dodge(&held_points(20), 50.0), 30), floor);
    let edge = held(dodge_soft(&held_points(20), 50.0), 45);
    assert!((1..3).all(|i| edge[i] >= floor[i] && edge[i] < from[i]), "from {from:?}, floor {floor:?}, edge {edge:?}");
    // Red is the largest channel and only rises under Highlights: it stays between its original value
    // and white.
    assert!((from[0]..=255).contains(&edge[0]), "red at the soft edge: from {from:?}, edge {edge:?}");
}

#[test]
fn airbrush_off_ignores_the_times_of_a_moving_stroke() {
    // With the toggle off the times a drag's points may carry change nothing: the stroke is the
    // same as one without them.
    let timed = moving_points(8);
    let untimed: Vec<Value> = (0..=8).map(|k| json!([12.0 + 6.0 * f64::from(k), 20.0, 1.0])).collect();
    assert_eq!(dodged(false, &timed, 10.0), dodged(false, &untimed, 10.0));
}

/// The params for a soft tip: the same fixture with Hardness 50 %, so a dab's own coverage falls
/// from 1.0 inside 10 px to 0 at the 20 px edge.
///
/// Smoothing is off here: the session's default 10 % Smoothing makes the brush trail the pointer to
/// the second spot, so the probes would no longer sit at the distances the test reasons about.
fn dodge_soft(points: &[Value], exposure: f64) -> Value {
    json!({"points": points, "size": 40, "hardness": 50, "exposure": exposure, "range": "midtones", "protectTones": true, "smoothing": false})
}

#[test]
fn a_soft_edge_redeposit_keeps_the_dab_s_own_strength() {
    // One stroke, soft tip: press and hold at (30, 20), then the pointer moves to (44, 20) and holds
    // again. The first spot's core is already at the stroke's full coverage, so the dabs of the
    // second spot reach it only with their falloff - and a grazing dab has to deposit its falloff,
    // not the full pass that pixel already carries. Otherwise the brush loses its strength wherever
    // a stroke doubles back, and the edge of a soft tip turns into a step.
    let hold = |x: f64, first: usize| -> Vec<Value> { (0..=2).map(|k| json!([x, 20.0, 1.0, 0.0, 0.0, 0.0, (first + k) as f64 * 100.0])).collect() };
    // Pixels in the first spot's core that the second spot only grazes (24, 26, 28, 30 - the second
    // press at 44 reaches them with 40 %, 60 %, 80 % and 100 % of its tip), and pixels out on the
    // second spot's own edge that the first stroke never touched (54, 56, 58).
    let probes = [24i32, 26, 28, 30, 54, 56, 58];
    let profile = |points: Vec<Value>| -> Vec<i32> {
        let mut s = grey();
        airbrush(&mut s, true);
        s.execute("paint.dodge", dodge_soft(&points, 10.0)).unwrap();
        probes.iter().map(|&x| rgb_at(&s, x, 20)[0]).collect()
    };
    // The same stroke stopped after the first spot, and after the move to the second.
    let (before, after) = (profile(hold(30.0, 0)), profile(hold(30.0, 0).into_iter().chain(hold(44.0, 3)).collect()));
    let delta: Vec<i32> = (0..probes.len()).map(|i| after[i] - before[i]).collect();
    assert!(delta.iter().all(|&d| d > 0), "the second spot's dabs still deposit over the first spot's core: {delta:?}");
    for pair in delta[..4].windows(2) {
        assert!(pair[1] > pair[0], "the closer to the second press, the more of that dab's own coverage lands: {delta:?} (before {before:?}, after {after:?})");
    }
    // The second disc keeps its own gradient: where its dab covers the pixel fully (54, inside its
    // 10 px core and outside the first stroke's tip) it deposits more than at its faint edge
    // (56, 58 out in the falloff), and that edge is a slope rather than a step.
    assert!(delta[4] > delta[5] && delta[5] >= delta[6], "the second spot's own edge falls off with its coverage: {delta:?}");
    assert!(after.iter().all(|&v| (0..=255).contains(&v)), "inside the tone curve: {after:?}");
    // And a grey stays a grey across the whole overlapping stroke.
    let mut s2 = grey();
    airbrush(&mut s2, true);
    let both: Vec<Value> = hold(30.0, 0).into_iter().chain(hold(44.0, 3)).collect();
    s2.execute("paint.dodge", dodge_soft(&both, 10.0)).unwrap();
    let last = rgb_at(&s2, 44, 20);
    assert!(last[0] == last[1] && last[1] == last[2], "a grey stays a grey: {last:?}");
}

#[test]
fn more_held_dabs_deposit_more_at_the_same_exposure() {
    // The build-up follows the dabs on the spot: a longer hold lightens more, and any hold goes
    // past one dab - still inside the tone curve. (At Exposure 10 %, the issue's fixture: at
    // 50 % the curve is at its ceiling after a few passes and the 8-bit steps round away.)
    let (off, short, long) = (grey_dodged(false, &held_points(16), 10.0), grey_dodged(true, &held_points(4), 10.0), grey_dodged(true, &held_points(16), 10.0));
    assert!(off > 128, "the press itself tones the spot: {off}");
    assert!(short > off, "a held spot goes past one dab: {off} -> {short}");
    assert!(long > short, "and the longer it is held the more it lightens: {short} -> {long}");
    assert!(long <= 255, "inside the tone curve: {long}");
}

#[test]
fn the_held_live_stroke_draws_what_its_command_replays() {
    // The canvas draws the hold dab by dab and its commit takes those pixels; replaying the
    // journaled command paints the same picture.
    let mut s = grey();
    airbrush(&mut s, true);
    let mut live = LiveDab::begin(&s, "paint.dodge", &dodge(&held_points(0), 50.0)).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let shown = |live: &LiveDab| (live.doc.layer(id).unwrap().surface().unwrap().rgba(30, 20)[0] * 255.0).round() as i32;
    let mut each = vec![shown(&live)];
    for k in 1..=5u32 {
        let mut p = StrokePoint::new(30.0, 20.0, 1.0);
        p.time = f64::from(k) * 100.0;
        live.push(&[p]).unwrap();
        each.push(shown(&live));
    }
    for pair in each.windows(2) {
        assert!(pair[1] > pair[0], "the preview keeps lightening while held: {each:?}");
    }
    s.offer_live_dab(live).unwrap();
    let r = s.execute("paint.dodge", dodge(&held_points(5), 50.0)).unwrap();
    assert_eq!(r.get("fromLive").and_then(Value::as_bool), Some(true), "the commit took the preview's pixels");
    let committed = rgb_at(&s, 30, 20)[0];
    assert_eq!(committed, *each.last().unwrap(), "the commit is what the preview showed: {each:?} -> {committed}");
    let mut replay = grey();
    airbrush(&mut replay, true);
    replay.execute("paint.dodge", dodge(&held_points(5), 50.0)).unwrap();
    assert_eq!(rgb_at(&replay, 30, 20), [committed; 3], "and so is a replay of the same command");
}

/// A mouse hold's points carry no pen pressure (the marker at index 8 is 0): the command reads them
/// as the live stroke pushed them, so the commit still takes the preview's pixels.
#[test]
fn a_mouse_hold_without_pen_pressure_still_commits_the_preview() {
    let mut s = grey();
    airbrush(&mut s, true);
    let mut live = LiveDab::begin(&s, "paint.dodge", &dodge(&held_points(0), 50.0)).unwrap();
    for k in 1..=3u32 {
        let mut p = StrokePoint::new(30.0, 20.0, 1.0);
        p.time = f64::from(k) * 100.0;
        p.pressure_present = false;
        live.push(&[p]).unwrap();
    }
    s.offer_live_dab(live).unwrap();
    let mut points = held_points(0);
    points.extend((1..=3).map(|k| json!([30.0, 20.0, 1.0, 0.0, 0.0, 0.0, f64::from(k) * 100.0, 1.0, 0.0])));
    let r = s.execute("paint.dodge", dodge(&points, 50.0)).unwrap();
    assert_eq!(r.get("fromLive").and_then(Value::as_bool), Some(true), "the commit took the preview's pixels");
}

#[test]
fn one_dodge_history_state_per_held_stroke() {
    for on in [true, false] {
        let mut s = grey();
        airbrush(&mut s, on);
        let before = s.active().unwrap().history.past_len();
        s.execute("paint.dodge", dodge(&held_points(6), 50.0)).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.history.past_len(), before + 1, "one state, Build-up {on}");
        assert_eq!(s.journal.iter().next_back().unwrap().0, "paint.dodge", "Build-up {on}");
    }
}

#[test]
fn a_bad_or_huge_time_element_is_the_default_or_one_bounded_step_and_never_panics() {
    // A time is read as a number or taken as 0, the default a point without a time has. A
    // non-number, a null, a NaN and a negative time therefore add no dab at all: the stroke is the
    // one whose last point carries no time. An absurd time runs into the Brush tool's own guard for
    // a stalled timestamp (dynamics.rs drops the backlog and lays one dab), so at most one normal
    // interval lands - never a backlog, never a panic.
    let with_last_time = |bad: Value| -> Vec<Value> {
        (0..=3).map(|k| json!([30.0, 20.0, 1.0, 0.0, 0.0, 0.0, if k == 3 { bad.clone() } else { json!(k as f64 * 100.0) }])).collect()
    };
    let three_points = dodged(true, &held_points(2), 50.0);
    for bad in [json!("soon"), json!(null), json!(-5000.0), json!(f64::NAN)] {
        assert_eq!(dodged(true, &with_last_time(bad.clone()), 50.0), three_points, "{bad}: no dab from that point, as a point without a time");
    }
    let one_interval = dodged(true, &held_points(3), 50.0);
    for bad in [json!(1e12), json!(1e30)] {
        let got = dodged(true, &with_last_time(bad.clone()), 50.0);
        assert_eq!(got, one_interval, "{bad}: the stalled-timestamp guard lays one dab, not a backlog");
        assert!(got.iter().all(|&c| c <= 255), "{bad}: inside the tone curve: {got:?}");
    }
    let no_times: Vec<Value> = (0..=3).map(|_| json!([30.0, 20.0, 1.0])).collect();
    assert_eq!(dodged(true, &no_times, 50.0), dodged(true, &held_points(0), 50.0), "points that carry no times at all are the stroke they always were");
    let mut s = grey();
    airbrush(&mut s, true);
    assert!(s.execute("paint.dodge", dodge(&[json!("x")], 50.0)).is_err(), "a point that is not an array of numbers is refused");
}

#[test]
fn sponge_blur_and_sharpen_take_no_time_element() {
    // The other retouching tools keep today's points: a time element changes nothing for them, and
    // their held build-up stays inside the stroke's own limit. (Burn's Airbrush is #12665.)
    for (cmd, extra) in [("paint.sponge", json!({"flow": 50})), ("paint.blur", json!({"strength": 50})), ("paint.sharpen", json!({"strength": 50}))] {
        let at = |pts: Vec<Value>| {
            let mut s = grey();
            airbrush(&mut s, true);
            let mut p = json!({"points": pts, "size": 40, "hardness": 100});
            if let Some(map) = extra.as_object() {
                for (k, v) in map {
                    p[k] = v.clone();
                }
            }
            s.execute(cmd, p).unwrap();
            rgb_at(&s, 30, 20)
        };
        let held = at(held_points(6));
        let untime = at((0..=6).map(|_| json!([30.0, 20.0, 1.0])).collect());
        assert_eq!(held, untime, "{cmd}: a time element changes nothing");
    }
}
