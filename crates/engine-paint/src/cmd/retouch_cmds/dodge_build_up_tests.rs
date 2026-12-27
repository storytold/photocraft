//! #12681: Exposure is what each Dodge dab does, so overlapping dabs of one stroke build up, and
//! stop at what one dab at 100 % Exposure does.

use serde_json::{Value, json};

use super::tests::{paint_layer, rgba, session};

/// The red channel at the middle of a grey 128 document after one Dodge stroke per entry of
/// `strokes`, with the issue's tip (hard, 25 % spacing) at half its size.
fn dodged(strokes: &[&Value], exposure: u32) -> i32 {
    let mut s = session(80, 24, 8, "rgb");
    paint_layer(&mut s, |_, _| [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
    for points in strokes {
        s.execute("paint.dodge", json!({"points": points, "size": 20, "hardness": 100, "spacing": 25, "exposure": exposure})).unwrap();
    }
    (rgba(&s, 40, 12)[0] * 255.0).round() as i32
}

#[test]
fn overlapping_dodge_dabs_build_up_to_the_full_exposure_dab() {
    let click = json!([[40, 12]]);
    let drag = json!([[10, 12], [70, 12]]);
    let passes = Value::from((0..9).map(|i| json!([if i % 2 == 0 { 10 } else { 70 }, 12])).collect::<Vec<_>>());
    let limit = dodged(&[&click], 100);
    for exposure in [10, 50] {
        let (one, dragged, scrubbed) = (dodged(&[&click], exposure), dodged(&[&drag], exposure), dodged(&[&passes], exposure));
        assert!(one > 128 && dragged > one, "{exposure} %: a drag dodges more than a click: {one}, {dragged}");
        assert!(scrubbed > dragged || scrubbed == limit, "{exposure} %: going back and forth dodges more than a drag: {dragged}, {scrubbed}");
        assert!((limit - 2..=limit).contains(&scrubbed), "{exposure} %: 8 passes end at the 100 % dab: {scrubbed}, {limit}");
    }
    assert_eq!(dodged(&[&passes], 100), limit, "at 100 % the first dab is the limit");
    assert!(dodged(&[&drag, &drag], 100) > limit, "a second stroke starts from the dodged pixels");
}

/// The middle pixel after one Dodge stroke over `colour` with the params of `extra`.
fn dodged_colour(depth: u64, colour: [f32; 3], points: &Value, exposure: u32, extra: &Value) -> [f32; 4] {
    let mut s = session(80, 24, depth, "rgb");
    paint_layer(&mut s, |_, _| [colour[0], colour[1], colour[2], 1.0]);
    let mut p = json!({"points": points, "size": 20, "hardness": 100, "spacing": 25, "exposure": exposure});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    s.execute("paint.dodge", p).unwrap();
    rgba(&s, 40, 12)
}

#[test]
fn every_channel_ends_at_the_full_exposure_dab_of_its_own_curve() {
    let click = json!([[40, 12]]);
    let passes = Value::from((0..17).map(|i| json!([if i % 2 == 0 { 10 } else { 70 }, 12])).collect::<Vec<_>>());
    for (depth, colour, extra) in [
        // A Shadows stroke swapped from Burn has its own 100 % curve.
        (8, [0.0; 3], json!({"range": "shadows", "protectTones": false, "altSwap": true})),
        // Blue stays 0 in a 50 % dab, and rises in the 100 % one.
        (8, [0.75, 0.4, 0.0], json!({})),
        (8, [0.75, 0.4, 1.0 / 255.0], json!({})),
        (32, [0.75, 0.4, 0.0], json!({})),
        // Each range has its own linear curve in 32-bit RGB, which leaves black alone.
        (32, [0.0, 0.05, 0.3], json!({"range": "shadows"})),
        (32, [0.0, 0.3, 0.7], json!({"range": "highlights", "protectTones": false})),
    ] {
        let limit = dodged_colour(depth, colour, &click, 100, &extra);
        for exposure in [50, 100] {
            let got = dodged_colour(depth, colour, &passes, exposure, &extra);
            assert!((0..3).all(|c| (got[c] - limit[c]).abs() < 0.01), "{depth} bit {colour:?} at {exposure} %: {got:?}, limit {limit:?}");
        }
    }
}

#[test]
fn an_infinite_channel_leaves_the_others_toned() {
    let got = dodged_colour(32, [f32::INFINITY, 0.0, 0.3], &json!([[10, 12], [70, 12]]), 50, &json!({}));
    assert!(got[1] == 0.0 && got[2] > 0.3 && got[2] < 1.0, "{got:?}");
}
