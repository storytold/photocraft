//! #30236: the hue byte encodes 256 equal parts of a turn, with red at the wrap.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, HsbModel, apply};

// Work in integer sixths of a turn to check the filter independently of float conversion.
fn hue_byte([r, g, b]: [i32; 3]) -> i32 {
    let high = r.max(g).max(b);
    let span = high - r.min(g).min(b);
    if span == 0 {
        return 0;
    }
    let h = if high == r {
        g - b
    } else if high == g {
        2 * span + b - r
    } else {
        4 * span + r - g
    };
    (h * 256 + 3 * span).div_euclid(6 * span).rem_euclid(256)
}

#[test]
fn both_models_encode_the_rgb_grid_and_wrap_near_red() {
    let levels = || (0..=16).map(|i| (16 * i).min(255));
    let mut colors = vec![[255, 0, 1]]; // Just below one full turn.
    for r in levels() {
        for g in levels() {
            colors.extend(levels().map(|b| [r, g, b]));
        }
    }
    let area = Rect::new(0, 0, colors.len() as i32, 1);
    let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    src.write_region(area, &colors.iter().flatten().map(|&v| v as f32 / 255.0).collect::<Vec<_>>());
    for output in [HsbModel::Hsb, HsbModel::Hsl] {
        let out = apply(&src, &FilterParams::HsbHsl { input: HsbModel::Rgb, output }, area, area, None);
        let data = out.read_region(area);
        let (pixels, _) = data.as_chunks::<3>();
        assert_eq!(pixels.len(), colors.len());
        for (&rgb, px) in colors.iter().zip(pixels) {
            assert_eq!((px[0] * 255.0).round() as i32, hue_byte(rgb), "{output:?} {rgb:?}");
        }
    }
}

#[test]
fn higher_depths_keep_blue_at_two_thirds_of_a_turn() {
    let area = Rect::new(0, 0, 1, 1);
    for depth in [SampleType::U16, SampleType::F32] {
        let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, depth, true));
        src.fill_rect(area, &[0.0, 0.0, 1.0, 1.0]);
        for output in [HsbModel::Hsb, HsbModel::Hsl] {
            let out = apply(&src, &FilterParams::HsbHsl { input: HsbModel::Rgb, output }, area, area, None);
            assert!((out.pixel(0, 0)[0] - 2.0 / 3.0).abs() < 1.0 / 65535.0, "{depth:?} {output:?}");
        }
    }
}
