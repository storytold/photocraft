use super::*;
use photocraft_color::ColorMode;

#[test]
fn subpixel_smart_blur_softens_fine_stripes_but_keeps_high_contrast_edges() {
    let bounds = Rect::new(0, 0, 96, 16);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: false };
    let mut src = Image::new(bounds, 3);
    for (i, pixel) in src.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let x = i % 96;
        let level = match x {
            0..32 => {
                if x % 4 < 2 {
                    100
                } else {
                    120
                }
            }
            32..64 => {
                if x % 4 < 2 {
                    100
                } else {
                    160
                }
            }
            64..80 => 0,
            _ => 255,
        };
        pixel.fill(level as f32 / 255.0);
    }
    let out = Rect::new(4, 8, 92, 9);
    let mut previous = 100.0;
    for radius in [0.1, 0.25, 0.5, 0.75, 1.0, 3.0] {
        let result = smart_blur(&src, out, &ctx, radius, 25.0, BlurQuality::Low, SmartBlurMode::Normal);
        let levels: Vec<_> = result.as_chunks::<3>().0.iter().map(|p| p[0] * 255.0).collect();
        assert!(levels[0] >= previous);
        previous = levels[0];
        let expected = match radius {
            0.1 => 100.0,
            0.5 => 103.0,
            1.0 => 107.0,
            3.0 => 110.0,
            _ => continue,
        };
        for (i, &v) in levels[..24].iter().enumerate() {
            let target = if i % 4 < 2 { expected } else { 220.0 - expected };
            assert!((v.round() - target).abs() <= 1.0, "radius {radius}, level {v}");
        }
        // Exclude the transition between the two stripe patterns.
        for (&actual, &original) in result[32 * 3..].iter().zip(&src.row(out)[32 * 3..]) {
            assert_eq!((actual * 255.0).round(), (original * 255.0).round());
        }
    }
}
