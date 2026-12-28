//! Synthetic RGB samples for the Levels Neutral Gray eyedropper (#25746).

use super::*;

#[test]
fn black_then_gray_eyedropper_matches_reference_gammas_and_pixels() {
    let pick =
        |base: &Value, picker, rgb: [u8; 3]| levels_eyedropper(base, picker, rgb.map(|v| f32::from(v) / 255.0), ColorMode::Rgb, Some(SampleType::U8)).unwrap();
    let black = pick(&json!({}), CurvesEyedropper::Black, [48; 3]);
    let gray = pick(&to_params(&black), CurvesEyedropper::NeutralGray, [30, 60, 90]);

    let Adjustment::Levels { master, per_channel, .. } = &gray else { panic!("expected Levels") };
    assert_eq!(master.in_black, 0.0);
    assert_eq!(master.gamma, 1.0);
    assert_eq!(master.in_white, 1.0);

    let expected_gammas = [1.84f32, 0.98, 0.55];
    for (channel, expected) in per_channel.iter().zip(expected_gammas) {
        assert!((channel.in_black - 48.0 / 255.0).abs() < 1e-4);
        assert!((channel.in_white - 1.0).abs() < 1e-4);
        assert!((channel.gamma - expected).abs() <= 0.02, "gamma {:.3} differs from reference {expected:.2} by more than 0.02", channel.gamma);
    }

    let apply = |rgb: [u8; 3]| -> [u8; 3] {
        std::array::from_fn(|i| {
            let v = photocraft_compose::adjust::levels_q(&per_channel[i], f32::from(rgb[i]) / 255.0, Some(255.0));
            let v = photocraft_compose::adjust::levels_q(master, v, Some(255.0));
            (v * 255.0).round() as u8
        })
    };

    // Reference outputs after Black=48 and NeutralGray=(30,60,90), within ±2 per channel.
    // The three gray rows correspond to the 80, 112 and 160 strips of the 17-strip 340px ramp.
    let cases: [([u8; 3], [u8; 3]); 8] = [
        ([200, 50, 50], [215, 2, 0]),
        ([50, 200, 50], [7, 186, 0]),
        ([50, 50, 200], [7, 2, 145]),
        ([255, 128, 0], [255, 97, 0]),
        ([30, 60, 90], [0, 14, 14]),
        ([80, 80, 80], [92, 38, 8]),
        ([112, 112, 112], [135, 77, 30]),
        ([160, 160, 160], [183, 136, 84]),
    ];
    for (input, expected) in cases {
        let got = apply(input);
        for c in 0..3 {
            let diff = i16::from(got[c]) - i16::from(expected[c]);
            assert!(diff.abs() <= 2, "{input:?}: got {got:?}, expected {expected:?}");
        }
    }
}

#[test]
fn neutral_sample_keeps_gammas_at_one_and_grayscale_rejects_gray_picker() {
    let pick =
        |base: &Value, picker, rgb: [u8; 3]| levels_eyedropper(base, picker, rgb.map(|v| f32::from(v) / 255.0), ColorMode::Rgb, Some(SampleType::U8)).unwrap();
    let black = pick(&json!({}), CurvesEyedropper::Black, [48; 3]);

    for base in [json!({}), to_params(&black)] {
        for sample in [[30; 3], [80; 3], [128; 3], [220; 3]] {
            let gray = pick(&base, CurvesEyedropper::NeutralGray, sample);
            let Adjustment::Levels { per_channel, .. } = gray else { panic!("expected Levels") };
            for channel in per_channel {
                assert!((channel.gamma - 1.0).abs() < 1e-4, "neutral {sample:?} produced gamma {}", channel.gamma);
            }
        }
    }

    // Re-picking a neutral gray over previously tinted gammas restores 1.00.
    let tinted = pick(&to_params(&black), CurvesEyedropper::NeutralGray, [30, 60, 90]);
    let neutralized = pick(&to_params(&tinted), CurvesEyedropper::NeutralGray, [128; 3]);
    let Adjustment::Levels { per_channel, .. } = neutralized else { panic!("expected Levels") };
    for channel in per_channel {
        assert!((channel.gamma - 1.0).abs() < 1e-4);
    }

    assert!(levels_eyedropper(&json!({}), CurvesEyedropper::NeutralGray, [0.5; 3], ColorMode::Grayscale, Some(SampleType::U8)).is_err());
}

#[test]
fn gray_eyedropper_clamps_above_white_point_and_respects_output_range() {
    let pick =
        |base: &Value, picker, rgb: [u8; 3]| levels_eyedropper(base, picker, rgb.map(|v| f32::from(v) / 255.0), ColorMode::Rgb, Some(SampleType::U8)).unwrap();
    let white = pick(&json!({}), CurvesEyedropper::White, [208; 3]);
    let gray = pick(&to_params(&white), CurvesEyedropper::NeutralGray, [220, 160, 100]);
    let Adjustment::Levels { per_channel, .. } = gray else { panic!("expected Levels") };
    assert!(per_channel[0].gamma < 1.0, "above-white red should darken, got {}", per_channel[0].gamma);
    assert!(per_channel[2].gamma > 1.0, "dark blue should brighten, got {}", per_channel[2].gamma);

    let compressed = json!({
        "red": {"inBlack": 20, "inWhite": 230, "outBlack": 30, "outWhite": 220},
        "green": {"inBlack": 20, "inWhite": 230, "outBlack": 30, "outWhite": 220},
        "blue": {"inBlack": 20, "inWhite": 230, "outBlack": 30, "outWhite": 220},
    });
    let neutral = pick(&compressed, CurvesEyedropper::NeutralGray, [128; 3]);
    let Adjustment::Levels { per_channel, .. } = neutral else { panic!("expected Levels") };
    for channel in per_channel {
        assert!((channel.gamma - 1.0).abs() < 1e-4);
    }
}

#[test]
fn minimum_width_ranges_reset_tinted_gamma_on_neutral_midpoint() {
    for in_black in [1u8, 4, 127, 253] {
        let in_white = in_black + 2;
        let mid = in_black + 1;
        let base = json!({
            "red": {"inBlack": in_black, "gamma": 2.0, "inWhite": in_white},
            "green": {"inBlack": in_black, "gamma": 0.6, "inWhite": in_white},
            "blue": {"inBlack": in_black, "gamma": 1.5, "inWhite": in_white},
        });
        let neutral = levels_eyedropper(&base, CurvesEyedropper::NeutralGray, [f32::from(mid) / 255.0; 3], ColorMode::Rgb, Some(SampleType::U8)).unwrap();
        let Adjustment::Levels { per_channel, .. } = neutral else { panic!("expected Levels") };
        for channel in per_channel {
            assert!((channel.gamma - 1.0).abs() < 1e-4, "range [{in_black}, {in_white}] midpoint {mid} left gamma {}", channel.gamma);
        }
    }
}

#[test]
fn fractional_interior_neutral_samples_keep_gamma_at_one() {
    let tinted = json!({
        "red": {"gamma": 1.8},
        "green": {"gamma": 0.9},
        "blue": {"gamma": 0.6},
    });
    let compressed = json!({
        "red": {"gamma": 1.8, "outBlack": 30, "outWhite": 220},
        "green": {"gamma": 0.9, "outBlack": 30, "outWhite": 220},
        "blue": {"gamma": 0.6, "outBlack": 30, "outWhite": 220},
    });
    for base in [json!({}), tinted, compressed] {
        for level in [0.5f32, 254.5] {
            let sample = [level / 255.0; 3];
            let gray = levels_eyedropper(&base, CurvesEyedropper::NeutralGray, sample, ColorMode::Rgb, Some(SampleType::U8)).unwrap();
            let Adjustment::Levels { per_channel, .. } = gray else { panic!("expected Levels") };
            for channel in per_channel {
                assert!((channel.gamma - 1.0).abs() < 1e-4, "fractional neutral {level}/255 produced gamma {}", channel.gamma);
            }
        }
    }
}

#[test]
fn unclipped_dark_samples_neutralize_through_shadow_toe() {
    for (sample_u8, expected_u8) in [([10u8, 60, 90], 52u8), ([4, 40, 40], 32)] {
        let sample = sample_u8.map(|v| f32::from(v) / 255.0);
        let target = rgb_luma(sample);
        let gray = levels_eyedropper(&json!({}), CurvesEyedropper::NeutralGray, sample, ColorMode::Rgb, Some(SampleType::U8)).unwrap();
        let Adjustment::Levels { per_channel, .. } = gray else { panic!("expected Levels") };

        // Continuous compositor output matches the luma target on every channel, including red
        // inside the shadow toe.
        for (channel, value) in per_channel.iter().zip(sample) {
            let out = photocraft_compose::adjust::levels(channel, value);
            assert!(
                (out - target).abs() < 1e-4,
                "{sample_u8:?}: gamma {:.4} rendered {:.2}/255 instead of target {:.2}/255",
                channel.gamma,
                out * 255.0,
                target * 255.0,
            );
        }

        // Quantized 8-bit compositor output is neutral with no dark red cast.
        let quantized: [u8; 3] = std::array::from_fn(|i| {
            let v = photocraft_compose::adjust::levels_q(&per_channel[i], sample[i], Some(255.0));
            (v * 255.0).round() as u8
        });
        assert_eq!(quantized, [expected_u8; 3], "{sample_u8:?} rendered {quantized:?}");

        // On 32-bit float documents, `levels_float` has no shadow toe, so the interior solve uses
        // the plain power curve and every channel (including red) hits the luma target directly.
        let float_gray = levels_eyedropper(&json!({}), CurvesEyedropper::NeutralGray, sample, ColorMode::Rgb, Some(SampleType::F32)).unwrap();
        let Adjustment::Levels { per_channel: float_channels, .. } = float_gray else { panic!("expected Levels") };
        for (channel, value) in float_channels.iter().zip(sample) {
            let out = photocraft_compose::adjust::levels_float(channel, value);
            assert!((out - target).abs() < 1e-4, "F32 {sample_u8:?}: gamma {:.4} rendered {out:.5} instead of target {target:.5}", channel.gamma);
        }
    }
}

#[test]
fn gray_eyedropper_float_out_of_range_channels_do_not_explode() {
    // Above input white on a 32-bit document: `levels_float` does not clip inputs, so the
    // one-level clamped integer solve would give red an extreme gamma (~0.021) and blow it past
    // 14x white. Red must keep its prior gamma while interior green and blue hit the unclipped
    // luma target.
    let white = levels_eyedropper(&json!({}), CurvesEyedropper::White, [208.0 / 255.0; 3], ColorMode::Rgb, Some(SampleType::F32)).unwrap();
    let sample = [220.0f32 / 255.0, 160.0 / 255.0, 100.0 / 255.0];
    let gray = levels_eyedropper(&to_params(&white), CurvesEyedropper::NeutralGray, sample, ColorMode::Rgb, Some(SampleType::F32)).unwrap();
    let Adjustment::Levels { per_channel, .. } = &gray else { panic!("expected Levels") };
    let unclipped = sample.map(|v| v / (208.0 / 255.0));
    let target = rgb_luma(unclipped);
    assert!((per_channel[0].gamma - 1.0).abs() < 1e-4, "F32 above-white red gamma changed to {}", per_channel[0].gamma);
    let red_out = photocraft_compose::adjust::levels_float(&per_channel[0], sample[0]);
    assert!((red_out - unclipped[0]).abs() < 1e-4, "F32 above-white red rendered {red_out}, expected unclipped {}", unclipped[0]);
    for i in [1, 2] {
        let out = photocraft_compose::adjust::levels_float(&per_channel[i], sample[i]);
        assert!((out - target).abs() < 1e-4, "F32 channel {i} rendered {out}, expected target {target}");
    }

    // Below input black on a 32-bit document: red with a prior non-unit gamma stays untouched
    // instead of blowing further below black, while interior green and blue hit the unclipped
    // luma target.
    let below_base = json!({
        "red": {"inBlack": 48, "gamma": 1.6, "inWhite": 255},
        "green": {"inBlack": 48, "gamma": 1.0, "inWhite": 255},
        "blue": {"inBlack": 48, "gamma": 1.0, "inWhite": 255},
    });
    let dark_sample = [30.0f32 / 255.0, 60.0 / 255.0, 90.0 / 255.0];
    let dark_gray = levels_eyedropper(&below_base, CurvesEyedropper::NeutralGray, dark_sample, ColorMode::Rgb, Some(SampleType::F32)).unwrap();
    let Adjustment::Levels { per_channel: dark_ch, .. } = &dark_gray else { panic!("expected Levels") };
    let dark_unclipped = dark_sample.map(|v| (v - 48.0 / 255.0) / ((255.0 - 48.0) / 255.0));
    let dark_target = rgb_luma(dark_unclipped);
    assert!((dark_ch[0].gamma - 1.6).abs() < 1e-4, "F32 below-black red gamma changed to {}", dark_ch[0].gamma);
    for i in [1, 2] {
        let out = photocraft_compose::adjust::levels_float(&dark_ch[i], dark_sample[i]);
        assert!((out - dark_target).abs() < 1e-4, "F32 dark channel {i} rendered {out}, expected target {dark_target}");
    }
}

#[test]
fn endpoint_clipping_neutral_pick_resets_tinted_gammas_but_preserves_degenerate_output_span() {
    let pick =
        |base: &Value, picker, rgb: [u8; 3]| levels_eyedropper(base, picker, rgb.map(|v| f32::from(v) / 255.0), ColorMode::Rgb, Some(SampleType::U8)).unwrap();

    // Tinted after Black=48, then picking a neutral sample below the black point resets to 1.00.
    let black = pick(&json!({}), CurvesEyedropper::Black, [48; 3]);
    let tinted_black = pick(&to_params(&black), CurvesEyedropper::NeutralGray, [30, 60, 90]);
    let reset_black = pick(&to_params(&tinted_black), CurvesEyedropper::NeutralGray, [30; 3]);
    let Adjustment::Levels { per_channel, .. } = reset_black else { panic!("expected Levels") };
    for channel in per_channel {
        assert!((channel.gamma - 1.0).abs() < 1e-4, "below-black neutral left gamma {}", channel.gamma);
    }

    // Tinted after White=208, then picking a neutral sample above the white point resets to 1.00.
    let white = pick(&json!({}), CurvesEyedropper::White, [208; 3]);
    let tinted_white = pick(&to_params(&white), CurvesEyedropper::NeutralGray, [220, 160, 100]);
    let reset_white = pick(&to_params(&tinted_white), CurvesEyedropper::NeutralGray, [220; 3]);
    let Adjustment::Levels { per_channel, .. } = reset_white else { panic!("expected Levels") };
    for channel in per_channel {
        assert!((channel.gamma - 1.0).abs() < 1e-4, "above-white neutral left gamma {}", channel.gamma);
    }

    // Default and compressed output ranges (including levels where f32 luma would drift by 1 ULP)
    // reset tinted gammas on pure black and pure white picks.
    let compressed = json!({
        "red": {"gamma": 2.1, "outBlack": 35, "outWhite": 53},
        "green": {"gamma": 0.7, "outBlack": 35, "outWhite": 53},
        "blue": {"gamma": 1.4, "outBlack": 35, "outWhite": 53},
    });
    let tinted_default = pick(&json!({}), CurvesEyedropper::NeutralGray, [10, 60, 90]);
    for base in [to_params(&tinted_default), compressed] {
        for sample in [[0; 3], [255; 3]] {
            let reset = pick(&base, CurvesEyedropper::NeutralGray, sample);
            let Adjustment::Levels { per_channel, .. } = reset else { panic!("expected Levels") };
            for channel in per_channel {
                assert!((channel.gamma - 1.0).abs() < 1e-4, "endpoint {sample:?} left gamma {}", channel.gamma);
            }
        }
    }

    // A degenerate output span (outBlack == outWhite) preserves existing channel gammas untouched.
    let degenerate = json!({
        "red": {"gamma": 2.0, "outBlack": 128, "outWhite": 128},
        "green": {"gamma": 0.6, "outBlack": 128, "outWhite": 128},
        "blue": {"gamma": 1.5, "outBlack": 128, "outWhite": 128},
    });
    for sample in [[0; 3], [128; 3], [255; 3]] {
        let kept = pick(&degenerate, CurvesEyedropper::NeutralGray, sample);
        let Adjustment::Levels { per_channel, .. } = kept else { panic!("expected Levels") };
        for (channel, expected) in per_channel.iter().zip([2.0f32, 0.6, 1.5]) {
            assert!((channel.gamma - expected).abs() < 1e-3, "degenerate span changed gamma {} -> {}", expected, channel.gamma);
        }
    }
}

#[test]
fn repeat_gray_pick_preserves_highlight_gammas_above_input_white() {
    let gamma = 1.2f32.ln() / 1.4f32.ln();
    let base = json!({
        "red": {"inWhite": 150, "gamma": 1.0},
        "green": {"inWhite": 150, "gamma": gamma},
        "blue": {"inWhite": 150, "gamma": gamma},
    });
    let sample = [210.0f32 / 255.0, 180.0 / 255.0, 180.0 / 255.0];
    let render = |adj: &Adjustment| -> [f32; 3] {
        let Adjustment::Levels { per_channel, .. } = adj else { panic!("expected Levels") };
        std::array::from_fn(|i| photocraft_compose::adjust::levels_float(&per_channel[i], sample[i]))
    };
    let before = from_params("levels", &base, None, ColorMode::Rgb).unwrap();
    for value in render(&before) {
        assert!((value - 1.4).abs() < 1e-3, "base sample should render near 1.4, got {:?}", render(&before));
    }

    let gray = levels_eyedropper(&base, CurvesEyedropper::NeutralGray, sample, ColorMode::Rgb, Some(SampleType::F32)).unwrap();
    let Adjustment::Levels { per_channel, .. } = &gray else { panic!("expected Levels") };
    for (channel, expected) in per_channel.iter().zip([1.0f32, gamma, gamma]) {
        assert!((channel.gamma - expected).abs() < 1e-4, "gamma {expected:.4} changed to {:.4}", channel.gamma);
    }
    for value in render(&gray) {
        assert!((value - 1.4).abs() < 1e-3, "repeat pick rendered {:?}, not neutral 1.4", render(&gray));
    }
}

#[test]
fn gray_pick_uses_threshold_for_equal_input_endpoints() {
    let base = json!({
        "red": {"inBlack": 128, "inWhite": 128, "gamma": 2.0},
    });
    let sample = [128.25f32 / 255.0, 128.0 / 255.0, 128.0 / 255.0];
    let gray = levels_eyedropper(&base, CurvesEyedropper::NeutralGray, sample, ColorMode::Rgb, Some(SampleType::U8)).unwrap();
    let Adjustment::Levels { per_channel, .. } = gray else { panic!("expected Levels") };

    let target = rgb_luma([0.0, 128.0 / 255.0, 128.0 / 255.0]);
    assert!((target - 0.395).abs() < 0.002, "threshold target drifted to {target}");
    for channel in &per_channel[1..] {
        let out = photocraft_compose::adjust::levels(channel, 128.0 / 255.0);
        assert!((out - target).abs() < 1e-4, "green/blue rendered {out}, expected {target}");
    }
    assert_eq!(per_channel[0].gamma, 2.0);
    let red = photocraft_compose::adjust::levels_q(&per_channel[0], 128.25 / 255.0, Some(255.0));
    assert!(red < 1e-4, "red threshold rendered {red}");
}

#[test]
fn gray_pick_on_a_float_document_thresholds_at_in_black() {
    // A 32-bit document with red's empty input range and output white 127.5: the float renderer
    // steps at the black point itself (levels_float), so the sample above it stretches to the
    // output white and the gray pick keeps [0.5, 0.5, 0.5] neutral, where the 8-bit grid puts
    // stretched red at zero and would drive green and blue down to its luma.
    let base = json!({
        "red": {"inBlack": 128, "inWhite": 128, "outWhite": 127.5},
    });
    let sample = [128.25f32 / 255.0, 0.5, 0.5];
    let gray = levels_eyedropper(&base, CurvesEyedropper::NeutralGray, sample, ColorMode::Rgb, Some(SampleType::F32)).unwrap();
    let Adjustment::Levels { per_channel, .. } = gray else { panic!("expected Levels") };
    for channel in &per_channel {
        assert!((channel.gamma - 1.0).abs() < 1e-4, "float document left gamma {}", channel.gamma);
    }
    for (channel, v) in per_channel.iter().zip(sample) {
        let out = photocraft_compose::adjust::levels_float(channel, v);
        assert!((out - 0.5).abs() < 1e-3, "float document rendered {out}, not neutral 0.5");
    }

    // The same pick on an 8-bit document still steps on the 8-bit grid: stretched red is zero,
    // the target is the luma of [0, 0.5, 0.5], and green and blue take the gamma that reaches it.
    let eight = levels_eyedropper(&base, CurvesEyedropper::NeutralGray, sample, ColorMode::Rgb, Some(SampleType::U8)).unwrap();
    let Adjustment::Levels { per_channel, .. } = eight else { panic!("expected Levels") };
    let target = rgb_luma([0.0, 0.5, 0.5]);
    assert!((target - 0.3937).abs() < 1e-3, "8-bit target drifted to {target}");
    for channel in &per_channel[1..] {
        let out = photocraft_compose::adjust::levels(channel, 0.5);
        assert!((out - target).abs() < 1e-3, "8-bit green/blue rendered {out}, expected {target}");
    }
    let red = photocraft_compose::adjust::levels_q(&per_channel[0], 128.25 / 255.0, Some(255.0));
    assert!(red < 1e-4, "8-bit red threshold rendered {red}");
}

#[test]
fn gray_pick_keeps_prior_gamma_when_target_above_output_span() {
    let base = json!({
        "green": {"outWhite": 51, "gamma": 1.8},
    });
    let sample = [0.5f32; 3];
    let gray = levels_eyedropper(&base, CurvesEyedropper::NeutralGray, sample, ColorMode::Rgb, Some(SampleType::U8)).unwrap();
    let Adjustment::Levels { per_channel, .. } = gray else { panic!("expected Levels") };

    let target = rgb_luma([0.5, 0.1, 0.5]);
    assert!((target - 0.2139).abs() < 0.001);
    assert!((per_channel[1].gamma - 1.8).abs() < 1e-3, "green gamma reset to {}", per_channel[1].gamma);
    for channel in [&per_channel[0], &per_channel[2]] {
        let out = photocraft_compose::adjust::levels(channel, 0.5);
        assert!((out - target).abs() < 1e-4, "channel rendered {out}, expected {target}");
    }
}

#[test]
fn narrow_output_span_neutral_pick_sets_exact_unit_gamma() {
    let narrow = |out_black: u8, out_white: u8, gammas: [f32; 3]| {
        json!({
            "red": {"gamma": gammas[0], "outBlack": out_black, "outWhite": out_white},
            "green": {"gamma": gammas[1], "outBlack": out_black, "outWhite": out_white},
            "blue": {"gamma": gammas[2], "outBlack": out_black, "outWhite": out_white},
        })
    };

    let cases = [
        ("forward near-white", narrow(100, 101, [1.0; 3]), [254.999f32 / 255.0; 3]),
        ("inverted near-white", narrow(101, 100, [1.0; 3]), [254.999f32 / 255.0; 3]),
        ("forward near-black", narrow(100, 101, [1.0; 3]), [0.001f32 / 255.0; 3]),
        ("tinted forward near-white", narrow(100, 101, [2.0, 0.6, 1.5]), [254.999f32 / 255.0; 3]),
    ];

    for (label, base, sample) in cases {
        let gray = levels_eyedropper(&base, CurvesEyedropper::NeutralGray, sample, ColorMode::Rgb, Some(SampleType::U8)).unwrap();
        let Adjustment::Levels { per_channel, .. } = gray else { panic!("expected Levels") };
        for channel in per_channel {
            assert_eq!(channel.gamma, 1.0, "{label}: expected exact gamma 1.0, got {}", channel.gamma);
        }
    }
}

#[test]
fn non_finite_sample_and_degenerate_ranges_preserve_prior_gamma() {
    // Non-finite samples leave prior tinted gamma untouched even when target hits an endpoint.
    for sample in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for target in [0.0f32, 0.5, 1.0] {
            let mut ch = LevelsChannel { in_black: 0.0, gamma: 1.75, in_white: 1.0, out_black: 0.0, out_white: 1.0 };
            set_levels_gamma(&mut ch, sample, target, Some(255.0));
            assert_eq!(ch.gamma, 1.75, "non-finite sample {sample} with target {target} changed gamma");
        }
        assert!(levels_eyedropper(&json!({}), CurvesEyedropper::NeutralGray, [sample, 0.5, 0.5], ColorMode::Rgb, Some(SampleType::U8)).is_err());
    }

    // Degenerate input ranges or output spans leave prior tinted gamma untouched.
    let degenerate_channels = [
        LevelsChannel { in_black: 0.5, gamma: 1.75, in_white: 0.5, out_black: 0.0, out_white: 1.0 },
        LevelsChannel { in_black: 0.6, gamma: 1.75, in_white: 0.4, out_black: 0.0, out_white: 1.0 },
        LevelsChannel { in_black: 0.0, gamma: 1.75, in_white: 1.0, out_black: 0.5, out_white: 0.5 },
        LevelsChannel { in_black: 0.0, gamma: 1.75, in_white: 1.0, out_black: 0.5, out_white: 0.5 + 1e-7 },
    ];
    for mut ch in degenerate_channels {
        set_levels_gamma(&mut ch, 0.5, 0.5, Some(255.0));
        assert_eq!(ch.gamma, 1.75, "degenerate channel {ch:?} changed gamma");
    }

    // Mixed: one degenerate channel with agreeing stretched value stays untouched while valid
    // channels neutralize to 1.0.
    let mixed = json!({
        "red": {"gamma": 2.0, "outBlack": 128, "outWhite": 128},
        "green": {"gamma": 0.6, "outBlack": 0, "outWhite": 255},
        "blue": {"gamma": 1.5, "outBlack": 0, "outWhite": 255},
    });
    let gray = levels_eyedropper(&mixed, CurvesEyedropper::NeutralGray, [128.0 / 255.0; 3], ColorMode::Rgb, Some(SampleType::U8)).unwrap();
    let Adjustment::Levels { per_channel, .. } = gray else { panic!("expected Levels") };
    assert!((per_channel[0].gamma - 2.0).abs() < 1e-3, "degenerate red changed gamma to {}", per_channel[0].gamma);
    assert_eq!(per_channel[1].gamma, 1.0);
    assert_eq!(per_channel[2].gamma, 1.0);
}
