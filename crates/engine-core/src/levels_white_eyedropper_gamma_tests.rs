//! Synthetic RGB samples for the shared Levels picker (#25717).

use super::*;

#[test]
fn white_point_clears_a_gray_pick_without_resetting_the_composite() {
    let pick =
        |base: &Value, picker, rgb: [u8; 3]| levels_eyedropper(base, picker, rgb.map(|v| f32::from(v) / 255.0), ColorMode::Rgb, Some(SampleType::U8)).unwrap();
    let black = pick(&json!({"gamma": 1.4}), CurvesEyedropper::Black, [48; 3]);
    let gray = pick(&to_params(&black), CurvesEyedropper::NeutralGray, [30, 60, 90]);
    let Adjustment::Levels { master, per_channel: tinted, .. } = &gray else { panic!("expected Levels") };
    assert_ne!(tinted[1].gamma, tinted[2].gamma);

    let again = pick(&to_params(&gray), CurvesEyedropper::Black, [32; 3]);
    let Adjustment::Levels { per_channel, .. } = &again else { panic!("expected Levels") };
    for (before, after) in tinted.iter().zip(per_channel) {
        assert!((before.gamma - after.gamma).abs() < 0.01);
    }

    let white = pick(&to_params(&gray), CurvesEyedropper::White, [208; 3]);
    let Adjustment::Levels { master: composite, per_channel, .. } = white else { panic!("expected Levels") };
    assert_eq!(composite.gamma, master.gamma);
    for channel in per_channel {
        assert_eq!(channel.gamma, 1.0);
        assert_eq!(channel.in_black, 48.0 / 255.0);
        assert_eq!(channel.in_white, 208.0 / 255.0);
        let middle = photocraft_compose::adjust::levels(&channel, 128.0 / 255.0);
        assert!((middle - 0.5).abs() <= 1.0 / 255.0);
    }
}
