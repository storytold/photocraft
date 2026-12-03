use craft_cms::Builtin;
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Adjustment, Document, Layer, LayerContent};
use photocraft_geom::{Rect, Size};

fn render_ramp(depth: SampleType, profile: Option<Builtin>, inputs: &[f32], (exposure, offset, gamma): (f32, f32, f32)) -> Vec<f32> {
    let size = Size::new(inputs.len() as u32, 1);
    let mut doc = Document::new("Gray ramp", size, ColorMode::Grayscale, depth);
    doc.icc_profile = profile.map(|p| p.profile().to_bytes());
    let mut pixels = Layer::raster("Ramp", doc.pixel_format());
    let surface = pixels.surface_mut().unwrap();
    for (x, &input) in inputs.iter().enumerate() {
        surface.fill_rect(Rect::from_xywh(x as i32, 0, 1, 1), &[input / 255.0, 1.0]);
    }
    doc.layers.push(pixels);
    doc.layers.push(Layer::new("Exposure", LayerContent::Adjustment(Adjustment::Exposure { exposure, offset, gamma })));
    crate::render(&doc, doc.bounds()).px.into_iter().map(|p| p[0] * 255.0).collect()
}

#[test]
fn embedded_gray_gamma_22_follows_the_measured_exposure_ramps() {
    let inputs = [0.0, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 48.0, 64.0, 96.0, 128.0, 160.0, 192.0, 224.0, 240.0, 255.0];
    for (settings, expected) in [
        ((1.0, 0.0, 1.0), [0, 0, 1, 5, 11, 22, 44, 66, 88, 132, 175, 219, 255, 255, 255, 255]),
        ((2.0, 0.0, 1.0), [0, 0, 2, 7, 15, 30, 60, 90, 120, 180, 240, 255, 255, 255, 255, 255]),
        ((-1.0, 0.0, 1.0), [0, 0, 0, 1, 6, 12, 23, 35, 47, 70, 93, 117, 140, 163, 175, 186]),
        ((0.0, 0.1, 1.0), [90, 90, 90, 90, 90, 90, 94, 99, 107, 127, 152, 179, 208, 237, 252, 255]),
        ((0.0, 0.0, 2.0), [0, 16, 23, 32, 45, 64, 90, 111, 128, 156, 181, 202, 221, 239, 247, 255]),
    ] {
        let actual = render_ramp(SampleType::U8, Some(Builtin::GrayGamma22), &inputs, settings);
        for ((input, actual), expected) in inputs.into_iter().zip(actual).zip(expected) {
            assert!((actual.round() - expected as f32).abs() <= 1.0, "{settings:?} at {input}: {actual} vs {expected}");
        }
    }
    // Half scale is 127.5 on the 255 scale and is still displayed as gray 128.
    // An exact 128/255 input instead gives 175.4 under the specified power law.
    let actual = render_ramp(SampleType::U16, Some(Builtin::GrayGamma22), &[127.5], (1.0, 0.0, 1.0))[0];
    assert!((actual - 174.4).abs() <= 0.5, "16-bit midgray: {actual}");
}

#[test]
fn gray_exposure_keeps_dot_gain_other_profiles_and_untagged_gray() {
    for depth in [SampleType::U8, SampleType::U16] {
        for profile in [None, Some(Builtin::DotGain20Compat), Some(Builtin::SGray)] {
            let actual = render_ramp(depth, profile, &[128.0], (1.0, 0.0, 1.0))[0];
            assert!((actual.round() - 191.0).abs() <= 1.0, "{depth:?}, {profile:?}: {actual}");
        }
    }
    let actual = render_ramp(SampleType::F32, Some(Builtin::GrayGamma22), &[64.0], (1.0, 0.0, 1.0))[0];
    assert!((actual - 128.0).abs() < 0.01, "float gray still doubles the stored value: {actual}");
}

#[test]
fn neutral_gray_gamma_22_exposure_preserves_shadows() {
    let inputs = [0.0, 1.0, 2.0, 3.0, 4.0, 8.0];
    let actual = render_ramp(SampleType::U8, Some(Builtin::GrayGamma22), &inputs, (0.0, 0.0, 1.0));
    assert_eq!(actual.iter().map(|v| v.round()).collect::<Vec<_>>(), inputs);
}
