//! #26051: picking a Result colour in Replace Color sets the Lightness slider to the plain HSL
//! lightness difference (`(tl - fl) * 100`), rather than inverting `replace_color_masked`.

use super::{replace_color_shift, rgb_to_hsl};

fn u8_rgb(r: u8, g: u8, b: u8) -> [f32; 3] {
    [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0]
}

#[test]
fn moving_between_fully_saturated_colours_leaves_saturation_alone() {
    let (from, to) = (u8_rgb(255, 200, 200), u8_rgb(255, 201, 201));
    assert_eq!(replace_color_shift(from, to).1, 0.0);
    for level in 1..=255 {
        assert_eq!(rgb_to_hsl(u8_rgb(level, 0, 0))[1], 1.0);
        assert_eq!(rgb_to_hsl(u8_rgb(255 - level, 255, 255))[1], 1.0);
    }
}

#[test]
fn measured_blue_to_sage_green_sets_plain_lightness_difference() {
    let (h, s, l) = replace_color_shift(u8_rgb(0, 0, 255), u8_rgb(128, 192, 128));
    assert_eq!((h.round(), s.round(), l.round()), (-120.0, -66.0, 13.0), "got ({h}, {s}, {l})");
}

#[test]
fn lightness_is_plain_hsl_difference_for_lighter_and_darker_picks() {
    let sample = u8_rgb(0, 0, 255); // HSL lightness 0.5
    let (_, _, fl) = rgb_to_hsl(sample);

    for (pick, want_rounded) in [
        (u8_rgb(128, 192, 128), 13.0), // lighter: +12.75 -> +13 (not +25)
        (u8_rgb(0, 0, 128), -25.0),    // darker: -24.90 -> -25 (not -50)
        (u8_rgb(255, 255, 255), 50.0), // white: +50 (not +100)
        (u8_rgb(0, 0, 0), -50.0),      // black: -50 (not -100)
    ] {
        let (_, _, tl) = rgb_to_hsl(pick);
        let (_, _, l) = replace_color_shift(sample, pick);
        let expected = (tl - fl) * 100.0;
        assert!((l - expected).abs() < 1e-4, "pick {pick:?}: got {l}, want {expected}");
        assert_eq!(l.round(), want_rounded, "pick {pick:?}: rounded {l} != {want_rounded}");
    }

    // Extremes and out-of-range inputs stay within the -100..=100 slider range.
    assert_eq!(replace_color_shift([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).2, 100.0);
    assert_eq!(replace_color_shift([1.0, 1.0, 1.0], [0.0, 0.0, 0.0]).2, -100.0);
    assert_eq!(replace_color_shift([0.0, 0.0, 0.0], [2.0, 2.0, 2.0]).2, 100.0);
    assert_eq!(replace_color_shift([2.0, 2.0, 2.0], [0.0, 0.0, 0.0]).2, -100.0);
}

#[test]
fn gray_pick_keeps_hue_and_saturation_rule_stays_unchanged() {
    let blue = u8_rgb(0, 0, 255);
    for (gray, want_l) in [(u8_rgb(192, 192, 192), 25.0), (u8_rgb(64, 64, 64), -25.0)] {
        let (h, s, l) = replace_color_shift(blue, gray);
        assert_eq!((h, s), (0.0, -100.0), "gray pick {gray:?} keeps hue 0 and drops saturation");
        assert_eq!(l.round(), want_l, "gray pick {gray:?}: got lightness {l}");
    }

    // Saturation inverts the shared Hue/Saturation transform (raising divides by 1 - s, lowering
    // multiplies by 1 + s), so doubling the saturation is +50.
    let muted = [0.25, 0.25, 0.75]; // S = 0.5, L = 0.5
    let (h_up, s_up, l_up) = replace_color_shift(muted, blue);
    assert_eq!((h_up.round(), s_up.round(), l_up.round()), (0.0, 50.0, 0.0));

    let (h_down, s_down, l_down) = replace_color_shift(blue, muted);
    assert_eq!((h_down.round(), s_down.round(), l_down.round()), (0.0, -50.0, 0.0));
}
