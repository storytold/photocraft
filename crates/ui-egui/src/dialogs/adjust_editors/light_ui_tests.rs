//! #6543: the Light Properties, in the whole app. A new layer shows six sliders at 0 in the
//! reference order; a drag on one changes that value alone through `layer.setAdjustment`.

use super::*;

fn settings(h: &Harness<'_, Box<PhotocraftApp>>) -> [f32; 6] {
    match layer(h).1 {
        Adjustment::Light { exposure, contrast, highlights, shadows, whites, blacks } => [exposure, contrast, highlights, shadows, whites, blacks],
        other => panic!("not a Light layer: {other:?}"),
    }
}

#[test]
fn each_slider_edits_its_own_value() {
    let mut h = app_harness("light", "rgb", 8);
    assert_eq!(settings(&h), [0.0; 6], "a new layer changes nothing");
    let tops = ["Exposure", "Contrast", "Highlights", "Shadows", "Whites", "Blacks"]
        .map(|caption| label_rect(&h, caption).unwrap_or_else(|| panic!("no {caption} row")).top());
    assert!(tops.windows(2).all(|w| w[0] < w[1]), "top to bottom: {tops:?}");
    let steps = history_len(&h);

    let mut before = settings(&h);
    for i in 0..6 {
        let r = sliders(&h)[i];
        drag(&mut h, r.center(), r.center() + vec2(r.width() * 0.2, 0.0));
        h.run_steps(4);
        let after = settings(&h);
        assert!(after[i] > before[i], "slider {i}: {before:?} to {after:?}");
        assert!((0..6).all(|k| k == i || after[k] == before[k]), "slider {i} changed another value: {before:?} to {after:?}");
        before = after;
    }
    assert_eq!(history_len(&h), steps + 1, "consecutive Properties edits of the layer share the one history state");
    assert!(h.state().live_adjust.is_none(), "the preview ended with the gesture");
}
