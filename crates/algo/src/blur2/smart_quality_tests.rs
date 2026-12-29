//! Smart Blur above each quality's dense range (#31991).
use super::*;
use crate::{FilterParams, apply_in};
use photocraft_color::{ColorMode, PixelFormat};
use photocraft_raster::Surface;

fn low_row(radius: f32, level: impl Fn(i32) -> u8) -> Vec<i32> {
    let area = Rect::new(0, 0, 200, 40);
    let mut image = Surface::new(PixelFormat::RGBA8);
    let row: Vec<u8> = (0..200)
        .flat_map(|x| {
            let v = level(x);
            [v, v, v, 255]
        })
        .collect();
    image.write_interleaved(area, &row.repeat(40));
    let params = FilterParams::SmartBlur { radius, threshold: 25.0, quality: BlurQuality::Low, mode: SmartBlurMode::Normal };
    let out = apply_in(&image, &params, area, area, None, area);
    (0..200).map(|x| (out.pixel(x, 20)[0] * 255.0).round() as i32).collect()
}

#[test]
fn low_quality_smooths_two_pixel_stripes_without_blurring_the_high_contrast_edge() {
    let row = low_row(10.0, |x| match x {
        0..100 => {
            if x % 4 < 2 {
                100
            } else {
                120
            }
        }
        100..150 => 0,
        _ => 255,
    });
    let smooth = &row[4..=90];
    assert!(smooth.iter().max().unwrap() - smooth.iter().min().unwrap() <= 1, "{smooth:?}");
    assert!(row[40..48].iter().all(|v| (*v - 110).abs() <= 1));
    assert_eq!(row[149..151], [0, 255]);
}

#[test]
fn one_line_fades_symmetrically_without_gaps_or_separate_copies() {
    for radius in [5, 10] {
        let row = low_row(radius as f32, |x| if x == 100 { 120 } else { 100 });
        let right = &row[100..=101 + radius];
        assert!(right[1] > 100 && right[0] < 120, "radius {radius}: {right:?}");
        assert!(right.windows(2).all(|p| p[0] >= p[1]), "radius {radius}: {right:?}");
        assert!(right.iter().eq(row[99 - radius..=100].iter().rev()), "radius {radius}: {:?}", &row[99 - radius..=101 + radius]);
    }
}

#[test]
fn a_lone_bright_pixel_always_contributes_to_its_own_blur() {
    let bounds = Rect::new(-100, -100, 101, 101);
    let mut src = Image::new(bounds, 1);
    let middle = src.data.len() / 2;
    src.data[middle] = 0.25;
    let ctx = Ctx { bounds, mode: ColorMode::Grayscale, alpha: false };
    let out = Rect::new(0, 0, 1, 1);
    for quality in [BlurQuality::Low, BlurQuality::Medium, BlurQuality::High] {
        for radius in 1..=100 {
            let value = smart_blur(&src, out, &ctx, radius as f32, 100.0, quality, SmartBlurMode::Normal)[0];
            assert!(value > 0.0 && value < 0.25, "{quality:?} at {radius} gave {value}");
        }
    }
}
