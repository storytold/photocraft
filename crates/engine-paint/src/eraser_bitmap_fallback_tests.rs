//! #17702: when the colour transform fails, the Eraser's grey for a Bitmap document is compared
//! with the cutoff of its own space, so the same colour is classified alike with or without it.

use super::bitmap_gray_fallback;

#[test]
fn a_mid_grey_is_dark_against_the_linear_cutoff_and_the_encoded_one_alike() {
    // 148 of 255 reflects about 30 % of the light: it is not lighter than the Dot Gain 20 %
    // cutoff, and being above the half-way encoded grey it is not darker than the other one.
    let grey = 148.0 / 255.0;
    let c = [grey, grey, grey, 1.0];
    assert!(bitmap_gray_fallback(c, true) < bitmap_gray_fallback(c, false), "the linear value of a mid grey is below its encoded one");
    assert!(bitmap_gray_fallback(c, true) <= 0.30, "{}", bitmap_gray_fallback(c, true));
    assert!(bitmap_gray_fallback(c, false) > 0.5, "{}", bitmap_gray_fallback(c, false));
}

#[test]
fn a_bright_green_is_light_against_the_linear_cutoff() {
    // 75 % green reflects about 0.37 of the light, weighted: above the Dot Gain 20 % cutoff, as the colour
    // transform classifies it. Summing the encoded channels first would give about 0.16, below it.
    let v = bitmap_gray_fallback([0.0, 0.75, 0.0, 1.0], true);
    assert!(v > 0.30, "{v}");
}
