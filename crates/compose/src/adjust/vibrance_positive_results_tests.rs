use super::{Transfer, vibrance_lin, vibrance_px};

#[test]
fn full_vibrance_preserves_detail_in_nearly_saturated_blue() {
    let [r, g, b] = vibrance_lin([0.02, 0.265, 1.0], 1.0);
    assert!(0.0 < r && r < 0.02);
    // Green stays a quarter of the way from the darkest channel to the brightest.
    assert!(((g - r) / (b - r) - 0.25).abs() < 1e-6);

    for c in [[0.4; 3], [0.0, 0.25, 1.0]] {
        assert_eq!(vibrance_lin(c, 1.0), c);
    }
}

#[test]
fn skin_hues_gain_less_saturation_than_blues_at_the_same_value() {
    let skin = vibrance_lin([0.6, 0.4, 0.3], 1.0);
    let blue = vibrance_lin([0.3, 0.4, 0.6], 1.0);
    let skin_saturation = 1.0 - skin[2] / skin[0];
    let blue_saturation = 1.0 - blue[0] / blue[2];
    assert!(0.5 < skin_saturation && skin_saturation < blue_saturation);
}

#[test]
fn saturation_after_vibrance_keeps_the_faint_red_and_green_in_blue() {
    let c = [0.008, 0.008, 0.5];
    let boosted = vibrance_lin(c, 1.0);
    let combined = vibrance_px(c, 1.0, 0.5, Transfer::Gamma(1.0), 1.0);
    // Equal red and green set the grey point, so Saturation should only move blue.
    assert!(combined[0] > 0.0 && (combined[0] - boosted[0]).abs() < 1e-6);
    assert!((combined[1] - boosted[1]).abs() < 1e-6);
    assert!(combined[2] > boosted[2] && combined[2] < 1.0);
}

#[test]
fn negative_vibrance_reduces_saturation_further_only_in_deep_shadows() {
    let remaining = |value| {
        let [r, _, b] = vibrance_lin([0.0, 0.0, value], -1.0);
        1.0 - r / b
    };
    assert!(remaining(0.01) < remaining(0.04));
    assert!(remaining(0.04) < remaining(0.25));
    assert!((remaining(0.25) - remaining(2.0)).abs() < 1e-6);
}
