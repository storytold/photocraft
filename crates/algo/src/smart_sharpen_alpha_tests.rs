//! Smart Sharpen treats coverage as its own channel without changing a solid colour (#32082).

use crate::{FilterParams, try_apply_in_with, try_apply_preview_in_with};
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};

#[test]
fn smart_sharpen_changes_soft_edges_but_unsharp_mask_preserves_coverage() {
    let area = Rect::new(0, 0, 384, 8);
    let mut layer = Surface::new(PixelFormat::RGBA8);
    layer.fill_rect(Rect::new(128, 0, 256, 8), &[0.5, 0.5, 0.5, 128.0 / 255.0]);
    layer.fill_rect(Rect::new(256, 0, 384, 8), &[0.5, 0.5, 0.5, 1.0]);
    let original = layer.to_interleaved(area);
    let apply = |params: &FilterParams| try_apply_in_with(&layer, params, area, area, None, area, &Interrupt::NONE).unwrap().to_interleaved(area);
    for radius in [1.0, 16.0] {
        let smart = FilterParams::SmartSharpen { amount: 150.0, radius, reduce_noise: 10.0 };
        let exact = apply(&smart);
        let preview = try_apply_preview_in_with(&layer, &smart, area, area, None, area, &Interrupt::NONE).unwrap().to_interleaved(area);
        for (&a, &b) in exact.iter().skip(3).step_by(4).zip(preview.iter().skip(3).step_by(4)) {
            assert!(a.abs_diff(b) <= 2, "alpha at radius {radius}: {a} vs {b}");
        }
        for pixels in [&exact, &preview] {
            let alpha = |x: usize| pixels[4 * x + 3];
            assert!(alpha(128) > 128, "beside empty pixels at radius {radius}");
            assert!(alpha(255) < 128, "beside opaque pixels at radius {radius}");
            assert_eq!([alpha(127), alpha(192), alpha(256)], [0, 128, 255]);
            for pixel in pixels.as_chunks::<4>().0.iter().filter(|pixel| pixel[3] > 0) {
                assert_eq!(&pixel[..3], &original[4 * 128..4 * 128 + 3]);
            }
        }
        let unsharp = apply(&FilterParams::UnsharpMask { amount: 150.0, radius, threshold: 0.0 });
        assert!(unsharp.iter().skip(3).step_by(4).eq(original.iter().skip(3).step_by(4)));
    }
}

/// Float layers keep what they get: rounding of the blurred coverage must not take an opaque pixel below 1.
#[test]
fn an_opaque_flat_float_layer_keeps_an_alpha_of_exactly_one() {
    let area = Rect::new(0, 0, 160, 64);
    let mut layer = Surface::new(PixelFormat::RGBA32F);
    layer.fill_rect(area, &[0.4, 0.5, 0.6, 1.0]);
    for radius in [0.3, 1.0, 2.5, 7.0, 16.0, 40.0] {
        let params = FilterParams::SmartSharpen { amount: 500.0, radius, reduce_noise: 0.0 };
        let exact = try_apply_in_with(&layer, &params, area, area, None, area, &Interrupt::NONE).unwrap();
        let preview = try_apply_preview_in_with(&layer, &params, area, area, None, area, &Interrupt::NONE).unwrap();
        for pixels in [exact.read_region(area), preview.read_region(area)] {
            assert!(pixels.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 1.0), "alpha at radius {radius}");
        }
    }
}
