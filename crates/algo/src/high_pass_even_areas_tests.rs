use super::*;
use photocraft_color::{PixelFormat, SampleType};

fn high(src: &Surface, area: Rect, radius: f32) -> Surface {
    apply_in(src, &FilterParams::HighPass { radius }, area, area, None, area)
}

#[test]
fn ramp_has_one_midpoint_away_from_edges() {
    let area = Rect::new(0, 0, 42, 3);
    let mut src = Surface::new(PixelFormat::RGBA8);
    for x in 0..area.x1 {
        let v = (6 * x) as f32 / 255.0;
        src.fill_rect(Rect::new(x, 0, x + 1, 3), &[v, v, v, 1.0]);
    }
    let result = high(&src, area, 2.0);
    for x in 6..36 {
        assert_eq!(result.pixel(x, 1)[0], 128.0 / 255.0, "x={x}");
    }
}

#[test]
fn residual_uses_the_stored_blur_at_each_radius() {
    let area = Rect::new(0, 0, 139, 5);
    let mut src = Surface::new(PixelFormat::RGBA8);
    for x in 0..area.x1 {
        let v = ((x * 31 + 17) % 256) as f32 / 255.0;
        src.fill_rect(Rect::new(x, 0, x + 1, 5), &[v, 1.0 - v, 0.3, 1.0]);
    }
    for radius in [0.3, 2.0, 5.0, 16.0, 63.0, 64.0, 1000.0] {
        let low = apply_in(&src, &FilterParams::GaussianBlur { radius }, area, area, None, area);
        let result = high(&src, area, radius);
        for x in 0..area.x1 {
            let (o, b, h) = (src.pixel(x, 2), low.pixel(x, 2), result.pixel(x, 2));
            for c in 0..3 {
                let expected = ((o[c] * 255.0).round() - (b[c] * 255.0).round() + 128.0).clamp(0.0, 255.0);
                assert_eq!((h[c] * 255.0).round(), expected, "radius={radius} x={x} channel={c}");
            }
            assert_eq!(o[3], h[3]);
        }
    }
}

#[test]
fn flat_areas_use_the_midpoint_in_the_stored_polarity() {
    let area = Rect::new(0, 0, 5, 5);
    for mode in [ColorMode::Grayscale, ColorMode::Lab, ColorMode::Rgb, ColorMode::Cmyk] {
        let fmt = PixelFormat::new(mode, SampleType::U8, false);
        let mut src = Surface::new(fmt);
        src.fill_rect(area, &vec![0.7; fmt.channels()]);
        let mid = if mode == ColorMode::Cmyk { 127.0 } else { 128.0 };
        for radius in [0.1, 3.0, 8.0, 64.0] {
            let result = high(&src, area, radius);
            assert!(result.pixel(2, 2).iter().all(|v| *v == mid / 255.0));
        }
    }
}

#[test]
fn higher_depths_keep_sub_byte_detail() {
    let area = Rect::new(0, 0, 5, 5);
    for sample in [SampleType::U16, SampleType::F32] {
        let mut src = Surface::new(PixelFormat::new(ColorMode::Grayscale, sample, false));
        src.fill_rect(area, &[0.5]);
        src.write_pixel(2, 2, &[0.501]);
        let result = high(&src, area, 2.0);
        let center = result.pixel(2, 2)[0];
        assert!(center > 0.5005 && center < 0.5011);
    }
}
