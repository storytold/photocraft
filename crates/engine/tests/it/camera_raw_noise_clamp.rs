//! #707: `filter.cameraRaw` must clamp the noise-reduction amounts to their
//! documented 0..100 range. Before the fix, `raw_params` deserialized the
//! params verbatim, so `noiseLuminance: 1e9` reached the guided filter as a
//! radius of ~3e9 and the command never finished.

use serde_json::json;

#[test]
fn camera_raw_clamps_noise_amounts() {
    let p = photocraft_engine::lens_cmds::raw_params("filter.cameraRaw", &json!({"noiseLuminance": 1e9, "noiseColor": 1e9})).expect("params parse");
    assert!((p.noise_luminance - 100.0).abs() < f32::EPSILON, "noiseLuminance 1e9 must clamp to 100, got {}", p.noise_luminance);
    assert!((p.noise_color - 100.0).abs() < f32::EPSILON, "noiseColor 1e9 must clamp to 100, got {}", p.noise_color);
}

#[test]
fn camera_raw_clamps_negative_noise_and_details() {
    let p = photocraft_engine::lens_cmds::raw_params(
        "filter.cameraRaw",
        &json!({
            "noiseLuminance": -5.0,
            "noiseColor": -5.0,
            "noiseLuminanceDetail": 1e9,
            "noiseColorDetail": -1.0
        }),
    )
    .expect("params parse");
    assert_eq!(p.noise_luminance, 0.0, "negative noiseLuminance must clamp to 0");
    assert_eq!(p.noise_color, 0.0, "negative noiseColor must clamp to 0");
    assert_eq!(p.noise_luminance_detail, 100.0, "detail must clamp to 100");
    assert_eq!(p.noise_color_detail, 0.0, "negative detail must clamp to 0");
}

#[test]
fn camera_raw_keeps_in_range_noise_untouched() {
    let p = photocraft_engine::lens_cmds::raw_params("filter.cameraRaw", &json!({"noiseLuminance": 25.0, "noiseColor": 40.0})).expect("params parse");
    assert_eq!(p.noise_luminance, 25.0);
    assert_eq!(p.noise_color, 40.0);
}

#[test]
fn camera_raw_clamps_luminance_contrast_and_color_smoothness() {
    let p = photocraft_engine::lens_cmds::raw_params("filter.cameraRaw", &json!({"noiseLuminanceContrast": 1e9, "noiseColorSmoothness": -3.0}))
        .expect("params parse");
    assert_eq!(p.noise_luminance_contrast, 100.0, "Luminance Contrast clamps to 100");
    assert_eq!(p.noise_color_smoothness, 0.0, "Color Smoothness clamps to 0");
    let rest = photocraft_engine::lens_cmds::raw_params("filter.cameraRaw", &json!({})).expect("params parse");
    assert_eq!((rest.noise_luminance_contrast, rest.noise_color_smoothness), (0.0, 50.0), "both at rest by default");
}

/// Luminance Contrast reaches the develop: with luminance noise reduction on, it brings back some of the texture the
/// smoothing took.
#[test]
fn luminance_contrast_brings_back_texture_the_smoothing_took() {
    let (w, h) = (48usize, 48usize);
    let noisy: Vec<[f32; 4]> = (0..w * h)
        .map(|i| {
            let v = 0.5 + 0.2 * (((i * 7919) % 101) as f32 / 100.0 - 0.5) + 0.1 * (((i % w) / 6 + (i / w) / 6) % 2) as f32;
            [v, v, v, 1.0]
        })
        .collect();
    let spread = |px: &[[f32; 4]]| {
        let mean = px.iter().map(|q| q[0]).sum::<f32>() / px.len() as f32;
        px.iter().map(|q| (q[0] - mean).powi(2)).sum::<f32>() / px.len() as f32
    };
    let develop = |contrast: f32| {
        let p = photocraft_engine::lens_cmds::raw_params("filter.cameraRaw", &json!({"noiseLuminance": 80.0, "noiseLuminanceContrast": contrast}))
            .expect("params parse");
        let mut px = noisy.clone();
        photocraft_algo::camera_raw::develop(&mut px, w, h, &p, &Default::default(), false);
        px
    };
    assert!(spread(&develop(100.0)) > spread(&develop(0.0)));
}
