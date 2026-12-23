//! #22746: the Clarity and Dehaze Properties, in the whole app. A new layer shows a Clarity and a
//! Dehaze slider at 0; a drag on one changes that value of the layer through `layer.setAdjustment`
//! (one history state) and keeps the other.

use super::*;

fn settings(h: &Harness<'_, Box<PhotocraftApp>>) -> (f32, f32) {
    match layer(h).1 {
        Adjustment::ClarityDehaze { clarity, dehaze } => (clarity, dehaze),
        other => panic!("not a Clarity and Dehaze layer: {other:?}"),
    }
}

/// The slider of the row captioned `caption`: the first one that ends below the caption's top
/// (the caption sits between two sliders, so the nearest centre is a tie).
fn slider_of(h: &Harness<'_, Box<PhotocraftApp>>, caption: &str) -> Rect {
    let top = label_rect(h, caption).unwrap_or_else(|| panic!("no {caption} row")).top();
    sliders(h).into_iter().find(|s| s.bottom() > top).unwrap_or_else(|| panic!("no slider below {caption}"))
}

#[test]
fn each_slider_edits_its_own_value() {
    let mut h = app_harness("clarityDehaze", "rgb", 8);
    assert_eq!(settings(&h), (0.0, 0.0), "a new layer changes nothing");
    let steps = history_len(&h);

    let r = slider_of(&h, "Dehaze");
    drag(&mut h, r.center(), r.center() + vec2(r.width() * 0.3, 0.0));
    h.run_steps(4);
    let (clarity, dehaze) = settings(&h);
    assert!(dehaze > 0.0, "a drag to the right raises Dehaze: {dehaze}");
    assert_eq!(clarity, 0.0, "Clarity is kept");
    assert_eq!(history_len(&h), steps + 1, "one history state");

    let r = slider_of(&h, "Clarity");
    drag(&mut h, r.center(), r.center() - vec2(r.width() * 0.3, 0.0));
    h.run_steps(4);
    let (clarity, kept) = settings(&h);
    assert!(clarity < 0.0, "a drag to the left lowers Clarity: {clarity}");
    assert_eq!(kept, dehaze, "Dehaze is kept");
    assert_eq!(history_len(&h), steps + 1, "consecutive Properties edits of the layer share the one history state");
    assert!(h.state().live_adjust.is_none(), "the preview ended with the gesture");
}
