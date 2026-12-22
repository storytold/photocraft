//! #25757: Match Color Fade has no selected source to fade when Source is None.

use super::{MatchColor, lab_stats, match_color};

fn pixels() -> Vec<[f32; 4]> {
    vec![[0.75, 0.28, 0.16, 1.0], [0.45, 0.38, 0.24, 0.65], [0.15, 0.72, 0.55, 1.0], [0.7, 0.4, 0.2, 0.0]]
}

#[test]
fn fade_is_ignored_without_a_source_and_other_controls_still_apply() {
    let original = pixels();
    let target = lab_stats(&original, None).unwrap();
    let apply = |fade| {
        let mut result = original.clone();
        match_color(&mut result, &target, None, &MatchColor { luminance: 132.0, intensity: 155.0, fade, neutralize: true, eight_bit_rgb: false });
        result
    };

    let zero = apply(0.0);
    for fade in 0..=100 {
        assert_eq!(zero, apply(fade as f32), "Fade {fade} without a source");
    }
    assert_ne!(zero, original, "luminance, intensity and neutralize remain active without a source");
    assert_eq!(zero[3], original[3], "fully transparent pixels remain unchanged");
    assert_eq!(zero[1][3], original[1][3], "partial alpha is preserved");
}

#[test]
fn explicit_source_fade_keeps_blend_behavior_and_full_fade_is_exact_original() {
    let original = pixels();
    let target = lab_stats(&original, None).unwrap();
    let source_pixels = [[0.18, 0.36, 0.82, 1.0], [0.24, 0.42, 0.7, 1.0]];
    let source = lab_stats(&source_pixels, None).unwrap();
    let options = |fade| MatchColor { luminance: 125.0, intensity: 140.0, fade, neutralize: false, eight_bit_rgb: false };

    let mut full_match = original.clone();
    match_color(&mut full_match, &target, Some(&source), &options(0.0));
    let mut half_fade = original.clone();
    match_color(&mut half_fade, &target, Some(&source), &options(50.0));
    let mut original_at_full_fade = original.clone();
    match_color(&mut original_at_full_fade, &target, Some(&source), &options(100.0));

    assert_eq!(original_at_full_fade, original);
    assert_eq!(half_fade[3], original[3]);
    for index in 0..3 {
        for channel in 0..3 {
            let expected = full_match[index][channel] * 0.5 + original[index][channel] * 0.5;
            assert!((half_fade[index][channel] - expected).abs() < 1.0e-6);
        }
    }
}
