use super::*;

fn ramp(bounds: Rect) -> Image {
    let mut image = Image::new(bounds, 3);
    let width = bounds.width() as usize;
    for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        px[0] = (i % width) as f32 / 255.0;
        px[1] = (i / width) as f32 / 255.0;
    }
    image
}

#[test]
fn zigzag_reads_the_measured_positions_for_each_style() {
    let bounds = Rect::new(0, 0, 256, 256);
    let src = ramp(bounds);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: false };
    for (style, amount, x, y, sx, sy) in [
        (ZigZagStyle::OutFromCenter, 50.0, 192, 128, 179.5, 128.0),
        (ZigZagStyle::OutFromCenter, -50.0, 192, 128, 204.5, 128.0),
        (ZigZagStyle::PondRipples, 100.0, 136, 128, 255.0, 255.0),
        (ZigZagStyle::PondRipples, -50.0, 192, 128, 142.0, 78.0),
        (ZigZagStyle::AroundCenter, 50.0, 192, 128, 168.9, 78.8),
        (ZigZagStyle::AroundCenter, -50.0, 192, 128, 168.9, 177.2),
        (ZigZagStyle::PondRipples, 50.0, 151, 151, 192.9, 192.9),
        (ZigZagStyle::OutFromCenter, 50.0, 170, 150, 167.1, 148.5),
        (ZigZagStyle::AroundCenter, 50.0, 100, 120, 98.9, 126.4),
    ] {
        let filter = FilterParams::ZigZag { style, amount, ridges: 5.0 };
        let px = kernel(&filter, &src, Rect::new(x, y, x + 1, y + 1), &ctx);
        let tolerance = if y == 128 { 0.5 } else { 1.5 };
        assert!((px[0] * 255.0 - sx).abs() < tolerance && (px[1] * 255.0 - sy).abs() < tolerance, "{px:?}");
    }
}

#[test]
fn zigzag_uses_the_selection_ellipse_and_zero_settings_are_identity() {
    let bounds = Rect::new(20, 10, 532, 266);
    let src = ramp(bounds);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: false };
    let style = ZigZagStyle::OutFromCenter;
    for (amount, ridges) in [(0.0, 5.0), (50.0, 0.0)] {
        let filter = FilterParams::ZigZag { style, amount, ridges };
        assert!(kernel(&filter, &src, bounds, &ctx) == src.data);
    }
    let filter = FilterParams::ZigZag { style, amount: 50.0, ridges: 5.0 };
    let out = kernel(&filter, &src, bounds, &ctx);
    assert!((out[(128 * 512 + 384) * 3] * 255.0 - 371.5).abs() < 0.5);
    assert_eq!(&out[..3], &src.data[..3]);
    assert_eq!(&out[(128 * 512 + 256) * 3..][..3], src.px(276, 138));
}
