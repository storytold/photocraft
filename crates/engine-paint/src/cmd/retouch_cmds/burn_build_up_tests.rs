//! #12664: Exposure is what each Burn dab does, so overlapping dabs of one stroke build up, and
//! stop at what one dab at 100 % Exposure does.

use serde_json::{Value, json};

use super::tests::{paint_layer, rgba, session};

/// The red channel at the middle of a grey 128 document after one Burn stroke per entry of `strokes`,
/// with the issue's tip (hard, 25 % spacing) at half its size.
fn burned(strokes: &[&Value], exposure: u32) -> i32 {
    let mut s = session(80, 24, 8, "rgb");
    paint_layer(&mut s, |_, _| [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
    for points in strokes {
        s.execute("paint.burn", json!({"points": points, "size": 20, "hardness": 100, "spacing": 25, "exposure": exposure})).unwrap();
    }
    (rgba(&s, 40, 12)[0] * 255.0).round() as i32
}

#[test]
fn overlapping_burn_dabs_build_up_to_the_full_exposure_dab() {
    let click = json!([[40, 12]]);
    let drag = json!([[10, 12], [70, 12]]);
    let passes = Value::from((0..9).map(|i| json!([if i % 2 == 0 { 10 } else { 70 }, 12])).collect::<Vec<_>>());
    let limit = burned(&[&click], 100);
    for exposure in [10, 50] {
        let (one, dragged, scrubbed) = (burned(&[&click], exposure), burned(&[&drag], exposure), burned(&[&passes], exposure));
        assert!(one < 128 && dragged < one, "{exposure} %: a drag burns more than a click: {one}, {dragged}");
        assert!(scrubbed < dragged || scrubbed == limit, "{exposure} %: going back and forth burns more than a drag: {dragged}, {scrubbed}");
        assert!((limit..=limit + 1).contains(&scrubbed), "{exposure} %: 8 passes end at the 100 % dab: {scrubbed}, {limit}");
    }
    assert_eq!(burned(&[&passes], 100), limit, "at 100 % the first dab is the limit");
    assert!(burned(&[&drag, &drag], 100) < limit, "a second stroke starts from the burned pixels");
}

#[test]
fn a_32_bit_burn_drag_reaches_the_limit_in_a_channel_the_first_dab_leaves_alone() {
    // At Exposure 50 % the measured 32-bit curve of the first dab leaves a channel at 1.0 as it is;
    // the 100 % dab burns it.
    let burn = |points: Value, exposure: u32| {
        let mut s = session(80, 24, 32, "rgb");
        paint_layer(&mut s, |_, _| [1.0, 0.5, 0.2, 1.0]);
        s.execute("paint.burn", json!({"points": points, "size": 20, "hardness": 100, "spacing": 25, "exposure": exposure})).unwrap();
        rgba(&s, 40, 12)
    };
    let limit = burn(json!([[40, 12]]), 100);
    let scrubbed = burn(Value::from((0..17).map(|i| json!([if i % 2 == 0 { 10 } else { 70 }, 12])).collect::<Vec<_>>()), 50);
    assert!(limit[0] < 0.99, "the 100 % dab burns the red channel: {limit:?}");
    for c in 0..3 {
        assert!((scrubbed[c] - limit[c]).abs() < 0.01, "going back and forth ends at the 100 % dab: {scrubbed:?}, {limit:?}");
    }
}

#[test]
fn a_32_bit_click_leaves_a_channel_the_first_dab_leaves_alone_with_airbrush_on_or_off() {
    // The second dab an Airbrush press lays on the same centre only adds the coverage the stroke
    // doesn't have yet, at the share the pixel's first dab used: at Exposure 50 % that is none for a
    // channel at 1.0, also on the partly covered pixels of a soft tip.
    for build_up in [false, true] {
        let mut s = session(80, 24, 32, "rgb");
        paint_layer(&mut s, |_, _| [1.0, 0.5, 0.2, 1.0]);
        s.execute("tools.setBrush", json!({"buildUp": build_up})).unwrap();
        s.execute("paint.burn", json!({"points": [[40, 12]], "size": 20, "hardness": 0, "exposure": 50, "range": "midtones", "protectTones": true})).unwrap();
        let mut burned_green = false;
        for x in 28..=52 {
            let px = rgba(&s, x, 12);
            assert_eq!(px[0], 1.0, "airbrush {build_up}: red at x = {x} stays at 1.0: {px:?}");
            burned_green |= px[1] < 0.5;
        }
        assert!(burned_green, "airbrush {build_up}: the click burns the other channels");
    }
}

#[test]
fn a_16_bit_first_dab_is_not_snapped_to_a_limit_within_a_level() {
    // A pixel's first dab keeps what the curve gives. Here that is the level the pixel has, though
    // the 100 % dab's limit is less than a 16-bit level away and rounds to the level below.
    let level = 65335.0 / 65535.0;
    let mut s = session(80, 24, 16, "rgb");
    paint_layer(&mut s, |_, _| [level, level, level, 1.0]);
    s.execute("paint.burn", json!({"points": [[40, 12]], "size": 20, "hardness": 100, "exposure": 1, "range": "shadows", "protectTones": false})).unwrap();
    let px = rgba(&s, 40, 12);
    assert_eq!((px[0] * 65535.0).round(), 65335.0, "the first dab keeps the curve's result: {px:?}");
}

#[test]
fn a_16_bit_airbrush_click_is_not_snapped_to_a_limit_within_a_level() {
    // The second dab an Airbrush press lays on the same centre adds nothing to a fully covered
    // pixel, and only coverage to a partly covered one, at the rim of a hard tip or across a soft
    // one. Neither may snap the pixel to the level below, as a click without Airbrush doesn't.
    let level = 65335.0 / 65535.0;
    for hardness in [100, 0] {
        let mut s = session(80, 24, 16, "rgb");
        paint_layer(&mut s, |_, _| [level, level, level, 1.0]);
        s.execute("tools.setBrush", json!({"buildUp": true})).unwrap();
        s.execute("paint.burn", json!({"points": [[40, 12]], "size": 20, "hardness": hardness, "exposure": 1, "range": "shadows", "protectTones": false}))
            .unwrap();
        for x in 28..=52 {
            let px = rgba(&s, x, 12);
            assert_eq!((px[0] * 65535.0).round(), 65335.0, "hardness {hardness}, x = {x}: the curve's result: {px:?}");
        }
    }
}

#[test]
fn a_32_bit_burn_keeps_a_channel_whose_limit_is_not_finite() {
    // Protect Tones scales a colour above white by `v * nl / l`, which overflows to infinity for a
    // channel this large: the first dab leaves it alone, and so must the dabs after it.
    let mut s = session(80, 24, 32, "rgb");
    paint_layer(&mut s, |_, _| [1e20, 0.5, 0.2, 1.0]);
    let points = Value::from((0..9).map(|i| json!([if i % 2 == 0 { 10 } else { 70 }, 12])).collect::<Vec<_>>());
    s.execute("paint.burn", json!({"points": points, "size": 20, "hardness": 100, "spacing": 25, "exposure": 50, "range": "midtones", "protectTones": true}))
        .unwrap();
    let px = rgba(&s, 40, 12);
    assert_eq!(px[0], 1e20, "the channel stays as it was: {px:?}");
    assert!(px.iter().all(|v| v.is_finite()), "no channel turns to NaN or infinity: {px:?}");
}
