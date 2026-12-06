use super::StrokeRenderer;
use crate::{BrushSettings, ColorDynamics, StrokePoint};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

#[test]
fn resolved_gray_dab_inversion_is_opt_in_and_leaves_static_and_rgb_colors_unchanged() {
    let area = Rect::new(0, 0, 32, 24);
    for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
        for mode in [ColorMode::Grayscale, ColorMode::Rgb] {
            let format = PixelFormat::new(mode, sample, mode == ColorMode::Rgb);
            for dynamic in [false, true] {
                let brush = BrushSettings {
                    size: 13.0,
                    pressure_size: false,
                    color: [1.0; 4],
                    background: [1.0; 4],
                    color_dynamics: ColorDynamics { enabled: dynamic, purity: 1.0, ..Default::default() },
                    ..Default::default()
                };
                let draw = |invert| {
                    let mut result = Surface::new(format);
                    let pre = result.clone();
                    let mut renderer = StrokeRenderer::new(&brush, Some(format), 1.0).with_inverted_gray_dabs(invert);
                    renderer.push(&[StrokePoint::new(12.5, 12.5, 0.5)]);
                    renderer.finish();
                    renderer.composite(&pre, &mut result, None, false, true);
                    result
                };
                let plain = draw(false);
                let inverted = draw(true);
                if dynamic && mode == ColorMode::Grayscale {
                    let a = plain.sample_channel(12, 12, 0);
                    let b = inverted.sample_channel(12, 12, 0);
                    let tolerance = match sample {
                        SampleType::U8 => 1.0 / 255.0,
                        SampleType::U16 => 1.0 / 65535.0,
                        SampleType::F32 => 8.0 * f32::EPSILON,
                    };
                    assert!((a + b - 1.0).abs() <= tolerance);
                    assert!(a < b, "purity's resolved red is inverted after gray conversion");
                } else {
                    assert_eq!(plain.read_region(area), inverted.read_region(area), "static colours and RGB, including alpha, are unchanged");
                }
            }
        }
    }
}
