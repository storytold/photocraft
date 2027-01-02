//! #12665: with the Burn tool's Airbrush toggle on - the brush's Build-up, as for Dodge (#12682) -
//! a pointer held still over one spot keeps laying dabs, and those dabs darken past the stroke's
//! first dab until they reach what one dab at 100 % Exposure does, where they stop. With it off, a
//! pointer held still adds nothing; a drag builds up either way (#12664, `burn_build_up_tests`).
//!
//! The reference application's measured greys (124 off, 94 held, 93 at 100 %) are not pinned here:
//! the epic's Burn tone curves are not in `main` yet, so this document would not give those numbers.
//! What is pinned is the rule the issue describes, against our own curve: held longer is never
//! lighter, the hold ends exactly at the 100 % one-dab result and never goes below it, and off
//! a hold stays one dab.

use serde_json::{Value, json};

use super::*;

/// A 60 x 40 8-bit RGB document filled with `rgb`.
fn filled(rgb: [f32; 3]) -> Session {
    filled_at(rgb, 8)
}

/// A 60 x 40 RGB document of `depth` bits filled with `rgb`.
fn filled_at(rgb: [f32; 3], depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "depth": depth, "mode": "rgb"})).unwrap();
    s.edit("fill", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let mut data = Vec::new();
        for _y in b.y0..b.y1 {
            for _x in b.x0..b.x1 {
                data.extend(photocraft_raster::from_rgba(&fmt, [rgb[0], rgb[1], rgb[2], 1.0]));
            }
        }
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    s
}

const GREY: [f32; 3] = [128.0 / 255.0; 3];

/// Every check reads the pixel under the held point, so a small tip is enough for hundreds of dabs.
const TIP: u32 = 8;

/// A press at (30, 20) plus `holds` repeats of that point, each 100 ms after the last: one airbrush
/// dab per repeat at the Brush tool's rate, which the issue leaves not measured.
fn held_points(holds: usize) -> Vec<Value> {
    (0..=holds).map(|k| json!([30.0, 20.0, 1.0, 0.0, 0.0, 0.0, k as f64 * 100.0])).collect()
}

/// The centre pixel after a Burn stroke of `points` on `rgb` with Build-up `on`: the issue's fixture
/// with a [`TIP`] hard tip, Exposure `exposure` %, with `extra` params on top.
fn burned_with(rgb: [f32; 3], on: bool, points: &[Value], exposure: f64, extra: &Value) -> [i32; 3] {
    let mut s = filled(rgb);
    s.execute("tools.setBrush", json!({"buildUp": on})).unwrap();
    let mut p = json!({"points": points, "size": TIP, "hardness": 100, "exposure": exposure, "range": "midtones", "protectTones": true});
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    s.execute("paint.burn", p).unwrap();
    rgb_at(&s, 30, 20)
}

fn burned(on: bool, points: &[Value], exposure: f64) -> i32 {
    burned_with(GREY, on, points, exposure, &json!({}))[0]
}

/// The active layer's pixel at (x, y), in 8-bit RGB.
fn rgb_at(s: &Session, x: i32, y: i32) -> [i32; 3] {
    let d = s.active().unwrap();
    let c = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y);
    [0, 1, 2].map(|i| (c[i] * 255.0).round() as i32)
}

#[test]
fn a_held_airbrush_burn_darkens_until_the_full_exposure_dab_and_stops_there() {
    // Airbrush off, Exposure 10 %: one pass. Held with it on: darker, step by step, down to what a
    // single click at 100 % does - and no further however long the hold.
    let one_pass = burned(false, &held_points(0), 10.0);
    let full = burned(false, &held_points(0), 100.0);
    assert!(full < one_pass && one_pass < 128, "the fixture burns, more at 100 %: {one_pass} vs {full}");
    let each: Vec<i32> = [0usize, 2, 6, 20, 200, 400].map(|holds| burned(true, &held_points(holds), 10.0)).to_vec();
    assert_eq!(each[0], one_pass, "a click is one pass with the toggle on too");
    assert!(each[2] < one_pass, "the hold darkens past the one pass: {each:?}");
    for pair in each.windows(2) {
        assert!(pair[1] <= pair[0], "held longer is never lighter: {each:?}");
    }
    assert!(each.iter().all(|&v| v >= full), "never below the 100 % one-dab result {full}: {each:?}");
    assert_eq!(each[4], full, "a long hold ends at the 100 % one-dab result: {each:?}");
    assert_eq!(each[5], full, "and stays there: {each:?}");
}

#[test]
fn at_full_exposure_a_held_airbrush_burn_is_one_dab() {
    let click = burned(false, &held_points(0), 100.0);
    assert_eq!(burned(true, &held_points(20), 100.0), click, "one dab at 100 % is already the limit");
}

#[test]
fn airbrush_off_a_held_burn_adds_nothing_after_the_first_dab() {
    let first = burned(false, &held_points(0), 10.0);
    for holds in [1, 8, 40] {
        assert_eq!(burned(false, &held_points(holds), 10.0), first, "off, {holds} repeats add nothing");
    }
}

#[test]
fn the_limit_is_the_full_exposure_dab_for_every_range_and_a_colour() {
    // The limit follows the 100 % one-dab curve of each setting, Protect Tones on or off, per
    // channel of a colour: a long hold lands on it, not on a grey or on another setting's.
    let red = [200.0 / 255.0, 60.0 / 255.0, 40.0 / 255.0];
    for range in ["shadows", "midtones", "highlights"] {
        for protect in [true, false] {
            let extra = json!({"range": range, "protectTones": protect});
            let one_pass = burned_with(red, false, &held_points(0), 10.0, &extra);
            let full = burned_with(red, false, &held_points(0), 100.0, &extra);
            let long = burned_with(red, true, &held_points(400), 10.0, &extra);
            assert_eq!(long, full, "{range}, Protect Tones {protect}: a long hold ends at the 100 % one dab (one pass {one_pass:?})");
        }
    }
}

#[test]
fn a_held_32_bit_burn_reaches_its_limit_where_the_measured_curve_leaves_a_channel_alone() {
    // At Exposure 50 % a 32-bit RGB Burn's first dab takes the measured linear curve, which leaves a
    // channel at 0, at 1 or above white as it is. The held limit, one 100 % Protect Tones dab, scales
    // those by luma, so the hold must still get there.
    for rgb in [[1.0, 0.0, 0.0], [1.5, 0.2, 0.0]] {
        let burn = |on: bool, holds: usize, exposure: f64| {
            let mut s = filled_at(rgb, 32);
            s.execute("tools.setBrush", json!({"buildUp": on})).unwrap();
            let p = json!({"points": held_points(holds), "size": TIP, "hardness": 100, "exposure": exposure, "range": "midtones", "protectTones": true});
            s.execute("paint.burn", p).unwrap();
            let d = s.active().unwrap();
            d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(30, 20)
        };
        let full = burn(false, 0, 100.0);
        assert!(full[0] < rgb[0], "{rgb:?}: one 100 % dab burns the red channel: {full:?}");
        let held = [0usize, 6, 400].map(|holds| burn(true, holds, 50.0));
        assert!(held[1][0] < held[0][0], "{rgb:?}: the hold darkens past the first dab: {held:?}");
        assert!(held[1][0] >= full[0], "{rgb:?}: never below the 100 % one dab: {held:?} vs {full:?}");
        for c in 0..3 {
            assert!((held[2][c] - full[c]).abs() < 1e-4, "{rgb:?}: a long hold ends at the 100 % one dab: {held:?} vs {full:?}");
        }
    }
}

#[test]
fn the_held_live_burn_draws_what_its_command_replays() {
    // The canvas draws the hold dab by dab and its commit takes those pixels; replaying the
    // journaled command paints the same picture.
    let mut s = filled(GREY);
    s.execute("tools.setBrush", json!({"buildUp": true})).unwrap();
    let p = |points: &[Value]| json!({"points": points, "size": TIP, "hardness": 100, "exposure": 10.0});
    let mut live = LiveDab::begin(&s, "paint.burn", &p(&held_points(0))).unwrap();
    assert!(live.wants_time(), "a Burn stroke with Build-up on asks the canvas to repeat the held point");
    let id = s.active().unwrap().active_layer.unwrap();
    let shown = |live: &LiveDab| (live.doc.layer(id).unwrap().surface().unwrap().rgba(30, 20)[0] * 255.0).round() as i32;
    let mut each = vec![shown(&live)];
    for k in 1..=5u32 {
        let mut q = StrokePoint::new(30.0, 20.0, 1.0);
        q.time = f64::from(k) * 100.0;
        live.push(&[q]).unwrap();
        each.push(shown(&live));
    }
    assert!(each.last() < each.first(), "the preview darkens while held: {each:?}");
    s.offer_live_dab(live).unwrap();
    let r = s.execute("paint.burn", p(&held_points(5))).unwrap();
    assert_eq!(r.get("fromLive").and_then(Value::as_bool), Some(true), "the commit took the preview's pixels");
    let committed = rgb_at(&s, 30, 20)[0];
    assert_eq!(committed, *each.last().unwrap(), "the commit is what the preview showed: {each:?} -> {committed}");
    assert_eq!(burned(true, &held_points(5), 10.0), committed, "and so is a replay of the same command");
}

#[test]
fn one_burn_history_state_per_held_stroke() {
    for on in [true, false] {
        let mut s = filled(GREY);
        s.execute("tools.setBrush", json!({"buildUp": on})).unwrap();
        let before = s.active().unwrap().history.past_len();
        s.execute("paint.burn", json!({"points": held_points(6), "size": 40, "hardness": 100})).unwrap();
        assert_eq!(s.active().unwrap().history.past_len(), before + 1, "one state, Build-up {on}");
        assert_eq!(s.journal.iter().next_back().unwrap().0, "paint.burn", "Build-up {on}");
    }
}
