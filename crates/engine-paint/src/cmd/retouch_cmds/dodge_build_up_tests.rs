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
