//! #25750: Levels with input black at or above input white, which only scripts, actions and
//! automation can pass (the dialog keeps white two levels above black), is a threshold at the
//! input white point. Measured on a 0..255 ramp in an 8-bit RGB document: (128, 128) gives 0 up
//! to level 128 and 255 above; (200, 50) gives 0 at level 48 and below and 255 at 64 and above;
//! (300, -20) gives 255 everywhere. Other crossing pairs are not measured; none may give NaN.

use super::*;
use crate::Session;

/// A 256 × 1 ramp of every 8-bit level in a new `depth`-bit RGB document.
fn ramp(depth: u64) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 256, "height": 1, "depth": depth, "mode": "rgb"})).unwrap();
    s.edit("ramp", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let data: Vec<f32> = (0..256).flat_map(|x| photocraft_raster::from_rgba(&fmt, [x as f32 / 255.0, x as f32 / 255.0, x as f32 / 255.0, 1.0])).collect();
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    s
}

/// The red channel of every ramp pixel, as samples in 0..1.
fn samples(s: &Session) -> Vec<f32> {
    let d = s.active().unwrap();
    let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..256).map(|x| surf.rgba(x, 0)[0]).collect()
}

/// `image.adjustments.levels` with the given input pair on an 8-bit ramp, as whole levels.
fn levels8(in_black: f64, in_white: f64) -> Vec<u32> {
    let mut s = ramp(8);
    s.execute("image.adjustments.levels", json!({"inBlack": in_black, "inWhite": in_white})).unwrap();
    samples(&s).iter().map(|v| (v * 255.0).round() as u32).collect()
}

fn assert_levels(out: &[u32], range: std::ops::RangeInclusive<usize>, want: u32, case: &str) {
    for x in range {
        assert_eq!(out[x], want, "{case}: level {x} -> {} (want {want}); ramp {out:?}", out[x]);
    }
}

#[test]
fn equal_input_points_are_a_threshold_at_that_level() {
    let out = levels8(128.0, 128.0);
    assert_levels(&out, 0..=128, 0, "(128, 128)");
    assert_levels(&out, 129..=255, 255, "(128, 128)");
}

#[test]
fn reversed_input_points_are_a_threshold_between_48_and_64() {
    let out = levels8(200.0, 50.0);
    assert_levels(&out, 0..=48, 0, "(200, 50)");
    assert_levels(&out, 64..=255, 255, "(200, 50)");
}

#[test]
fn reversed_input_points_outside_the_range_turn_every_level_white() {
    let out = levels8(300.0, -20.0);
    assert_levels(&out, 0..=255, 255, "(300, -20)");
}

#[test]
fn a_fractional_equal_pair_turns_the_next_level_white() {
    // Not measured; the threshold sits at 128.75, so 128 is at or below it and 129 above.
    let out = levels8(128.75, 128.75);
    assert_levels(&out, 0..=128, 0, "(128.75, 128.75)");
    assert_levels(&out, 129..=255, 255, "(128.75, 128.75)");
}

#[test]
fn a_crossing_pair_in_a_per_channel_record_is_a_threshold_too() {
    let mut s = ramp(8);
    s.execute("image.adjustments.levels", json!({"red": {"inBlack": 200, "inWhite": 50}})).unwrap();
    let d = s.active().unwrap();
    let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    let px = |x: i32| surf.rgba(x, 0).map(|v| (v * 255.0).round() as u32);
    assert_eq!(px(48), [0, 48, 48, 255], "red is thresholded, green and blue untouched");
    assert_eq!(px(64), [255, 64, 64, 255]);
}

#[test]
fn a_narrow_increasing_pair_keeps_todays_two_level_range() {
    // Not a crossing pair: white is still raised to two levels above black, as before.
    let a = from_params("levels", &json!({"inBlack": 128, "inWhite": 129}), None, ColorMode::Rgb).unwrap();
    let Adjustment::Levels { master, .. } = a else { panic!("not Levels: {a:?}") };
    assert_eq!((master.in_black * 255.0, master.in_white * 255.0), (128.0, 130.0));
}

#[test]
fn a_threshold_survives_a_partial_edit_and_reads_back() {
    let t = from_params("levels", &json!({"inBlack": 200, "inWhite": 50}), None, ColorMode::Rgb).unwrap();
    assert_eq!(from_params("levels", &to_params(&t), None, ColorMode::Rgb).unwrap(), t, "params round-trip");
    let edited = from_params("levels", &json!({"gamma": 1.5}), Some(&t), ColorMode::Rgb).unwrap();
    let (Adjustment::Levels { master: before, .. }, Adjustment::Levels { master: after, .. }) = (&t, &edited) else { panic!("not Levels") };
    assert_eq!((after.in_black, after.in_white, after.gamma), (before.in_black, before.in_white, 1.5), "editing the gamma keeps the threshold");
}

#[test]
fn stored_crossing_records_not_named_keep_todays_clamp() {
    // A file's reversed record that a partial edit does not name is still held to the dialog's
    // rule (out-of-range stored records are not measured).
    let stored = LevelsChannel { in_black: 200.0 / 255.0, in_white: 100.0 / 255.0, ..LevelsChannel::default() };
    let base = Adjustment::Levels { master: stored, per_channel: Default::default(), space: ToneSpace::Rgb, black: LevelsChannel::default() };
    let edited = from_params("levels", &json!({"gamma": 1.2}), Some(&base), ColorMode::Rgb).unwrap();
    let Adjustment::Levels { master, .. } = edited else { panic!("not Levels") };
    assert_eq!((master.in_black * 255.0, master.in_white * 255.0), (200.0, 202.0));
}

#[test]
fn no_input_pair_gives_nan_or_a_panic_at_any_depth() {
    let pairs =
        [(128.0, 128.0), (200.0, 50.0), (300.0, -20.0), (0.0, 0.0), (255.0, 255.0), (255.0, 0.0), (-50.0, -60.0), (1e30, -1e30), (-1e30, 1e30), (400.0, 300.0)];
    // Only 32-bit samples can hold a NaN, so there every pair meets every gamma; at 8 and 16 bit
    // the gammas take turns.
    let gammas = [0.01, 1.0, 9.99];
    let turns = pairs.iter().enumerate().flat_map(|(i, &pair)| [(8, pair, gammas[i % 3]), (16, pair, gammas[(i + 1) % 3])]);
    let float = pairs.iter().flat_map(|&pair| gammas.map(|gamma| (32, pair, gamma)));
    for (depth, (b, w), gamma) in turns.chain(float) {
        let mut s = ramp(depth);
        s.execute("image.adjustments.levels", json!({"inBlack": b, "inWhite": w, "gamma": gamma})).unwrap();
        let out = samples(&s);
        assert!(out.iter().all(|v| v.is_finite()), "{depth}-bit ({b}, {w}) gamma {gamma}: {out:?}");
    }
}
