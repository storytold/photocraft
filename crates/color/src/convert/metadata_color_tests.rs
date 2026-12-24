use super::*;
use crate::{Color, ColorMode};

#[test]
fn metadata_conversion_keeps_alpha_and_all_rgb_channels() {
    let transform = Transform::new(Builtin::LinearSrgb.profile(), Builtin::Srgb.profile(), Intent::RelativeColorimetric, true).unwrap();
    let mut color = Color::rgba(0.25, 0.5, 0.75, 0.37);
    convert_color_with_transform(&mut color, ColorMode::Rgb, ColorMode::Rgb, &transform);
    // The standard sRGB transfer of these linear samples; metadata is not pixel-quantized.
    for (actual, expected) in color.c.into_iter().zip([0.537099, 0.735357, 0.880825, 0.0]) {
        assert!((actual - expected).abs() < 0.0002);
    }
    assert_eq!(color.alpha, 0.37);
}

#[test]
fn gray_metadata_has_one_float_channel_and_keeps_alpha() {
    let transform = Transform::new(Builtin::LinearSrgb.profile(), Builtin::GrayGamma22.profile(), Intent::RelativeColorimetric, true).unwrap();
    let mut color = Color::rgba(0.25, 0.25, 0.25, 0.37);
    convert_color_with_transform(&mut color, ColorMode::Rgb, ColorMode::Grayscale, &transform);
    assert_eq!(color.mode, ColorMode::Grayscale);
    assert!((color.c[0] - 0.532521).abs() < 0.0002);
    assert_eq!(&color.c[1..], &[0.0; 3]);
    assert_eq!(color.alpha, 0.37);
}

#[test]
fn other_colour_models_and_refused_transforms_leave_metadata_unchanged() {
    let transform = Transform::new(Builtin::CoatedCmyk.profile(), Builtin::DotGain20Compat.profile(), Intent::RelativeColorimetric, true).unwrap();
    let original = Color::rgba(0.2, 0.4, 0.6, 0.37);
    let mut color = original;
    convert_color_with_transform(&mut color, ColorMode::Cmyk, ColorMode::Grayscale, &transform);
    assert_eq!(color, original);
    // RGB has only three inputs, so this four-input transform is refused as in Mode conversion.
    convert_color_with_transform(&mut color, ColorMode::Rgb, ColorMode::Grayscale, &transform);
    assert_eq!(color, original);
}
