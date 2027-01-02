//! #31990: Smart Blur fades in smoothly around the threshold and keeps single steps sharp
//! while blurring fine stripes of the same contrast.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{BlurQuality, FilterParams, SmartBlurMode, apply, apply_in, apply_tiled};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 200, y1: 100 };

/// The 200×100 test image from #31990: 2 px stripes of 100/120 (y < 50) and 100/160 (y >= 50)
/// for x < 100, black for 100..150, white for 150..200.
fn test_picture() -> Surface {
    let mut s = Surface::new(PixelFormat::RGBA8);
    let mut bytes = Vec::with_capacity((CANVAS.width() * CANVAS.height() * 4) as usize);
    for y in CANVAS.y0..CANVAS.y1 {
        for x in CANVAS.x0..CANVAS.x1 {
            let level: u8 = match x {
                0..100 if (x / 2) % 2 == 0 => 100,
                0..100 if y < 50 => 120,
                0..100 => 160,
                100..150 => 0,
                _ => 255,
            };
            bytes.extend_from_slice(&[level, level, level, 255]);
        }
    }
    s.write_interleaved(CANVAS, &bytes);
    s
}

fn level_at(s: &Surface, x: i32, y: i32) -> i32 {
    (s.rgba(x, y)[0] * 255.0).round() as i32
}

#[test]
fn stripes_fade_in_smoothly_around_threshold_and_black_white_stays_exact() {
    let src = test_picture();
    // Reference rows from #31990 (x = 4..12) at radius 3, Low quality.
    let cases: &[(f32, [i32; 8], [i32; 8])] = &[
        (10.0, [100, 100, 120, 120, 100, 100, 120, 120], [100, 100, 160, 160, 100, 100, 160, 160]),
        (19.0, [104, 104, 115, 115, 105, 106, 115, 114], [100, 100, 160, 160, 100, 100, 160, 160]),
        (20.0, [109, 110, 111, 110, 109, 110, 111, 110], [100, 100, 160, 160, 100, 100, 160, 160]),
        (21.0, [109, 110, 110, 110, 110, 110, 110, 110], [100, 100, 160, 160, 100, 100, 160, 160]),
        (25.0, [109, 109, 110, 110, 110, 110, 110, 111], [100, 100, 160, 160, 100, 100, 160, 160]),
        (59.0, [109, 109, 110, 110, 110, 110, 110, 110], [127, 129, 133, 131, 127, 129, 133, 131]),
        (60.0, [109, 109, 110, 110, 110, 110, 110, 110], [128, 130, 132, 131, 128, 129, 132, 131]),
        (61.0, [109, 109, 110, 110, 110, 110, 110, 110], [128, 129, 132, 131, 128, 129, 132, 131]),
        (100.0, [109, 109, 110, 111, 110, 109, 110, 111], [128, 128, 131, 131, 129, 128, 131, 131]),
    ];

    for &(threshold, ref120, ref160) in cases {
        let params = FilterParams::SmartBlur { radius: 3.0, threshold, quality: BlurQuality::Low, mode: SmartBlurMode::Normal };
        let out = apply(&src, &params, CANVAS, CANVAS, None);
        for (i, x) in (4..12).enumerate() {
            let got120 = level_at(&out, x, 20);
            let got160 = level_at(&out, x, 70);
            assert!((got120 - ref120[i]).abs() <= 2, "T={threshold} 100/120 x={x}: got {got120}, ref {}", ref120[i]);
            assert!((got160 - ref160[i]).abs() <= 2, "T={threshold} 100/160 x={x}: got {got160}, ref {}", ref160[i]);
        }
        // Black | white edge at x = 149 | 150 stays exact at every threshold.
        assert_eq!(level_at(&out, 149, 20), 0, "T={threshold}: black side of B|W edge");
        assert_eq!(level_at(&out, 150, 20), 255, "T={threshold}: white side of B|W edge");
    }
}

#[test]
fn single_step_stays_sharp_around_threshold() {
    let bounds = Rect::new(0, 0, 32, 16);
    let mut src = Surface::new(PixelFormat::RGBA8);
    let mut bytes = Vec::with_capacity((bounds.width() * bounds.height() * 4) as usize);
    for _y in bounds.y0..bounds.y1 {
        for x in bounds.x0..bounds.x1 {
            let level: u8 = if x < 10 { 100 } else { 160 };
            bytes.extend_from_slice(&[level, level, level, 255]);
        }
    }
    src.write_interleaved(bounds, &bytes);

    for threshold in [59.0, 60.0, 61.0] {
        let params = FilterParams::SmartBlur { radius: 3.0, threshold, quality: BlurQuality::Low, mode: SmartBlurMode::Normal };
        let out = apply(&src, &params, bounds, bounds, None);
        let left = level_at(&out, 9, 8);
        let right = level_at(&out, 10, 8);
        assert!((left - 102).abs() <= 2, "T={threshold} step left x=9: got {left}, expected within 2 of 102");
        assert!((right - 158).abs() <= 2, "T={threshold} step right x=10: got {right}, expected within 2 of 158");
    }
}

#[test]
fn isolated_line_above_threshold_is_preserved() {
    let bounds = Rect::new(0, 0, 32, 16);
    let rgb8 = PixelFormat::new(ColorMode::Rgb, SampleType::U8, false);
    for (line_level, fmt) in [(130u8, PixelFormat::RGBA8), (140u8, PixelFormat::RGBA8), (130u8, rgb8)] {
        let mut src = Surface::new(fmt);
        let ch = fmt.channels();
        let mut bytes = Vec::with_capacity((bounds.width() * bounds.height()) as usize * ch);
        for _y in bounds.y0..bounds.y1 {
            for x in bounds.x0..bounds.x1 {
                let level: u8 = if x == 16 { line_level } else { 100 };
                if ch == 4 {
                    bytes.extend_from_slice(&[level, level, level, 255]);
                } else {
                    bytes.extend_from_slice(&[level, level, level]);
                }
            }
        }
        src.write_interleaved(bounds, &bytes);

        let params = FilterParams::SmartBlur { radius: 3.0, threshold: 25.0, quality: BlurQuality::Low, mode: SmartBlurMode::Normal };
        let out = apply(&src, &params, bounds, bounds, None);
        assert_eq!(level_at(&out, 16, 8), line_level as i32, "line={line_level} {fmt:?}: isolated line should survive");
        assert_eq!(level_at(&out, 15, 8), 100, "line={line_level} {fmt:?}: adjacent left background should stay 100");
        assert_eq!(level_at(&out, 17, 8), 100, "line={line_level} {fmt:?}: adjacent right background should stay 100");
    }
}

#[test]
fn tiled_execution_matches_full_image() {
    let src = test_picture();
    for (radius, threshold, quality) in [(3.0, 19.0, BlurQuality::Low), (3.0, 60.0, BlurQuality::High), (12.0, 25.0, BlurQuality::High)] {
        let params = FilterParams::SmartBlur { radius, threshold, quality, mode: SmartBlurMode::Normal };
        let full_clamped = apply_in(&src, &params, CANVAS, CANVAS, None, CANVAS);
        let tiled_clamped = apply_tiled(&src, &params, CANVAS, CANVAS, None, 32, Some(CANVAS));
        let full_none = apply(&src, &params, CANVAS, CANVAS, None);
        let tiled_none = apply_tiled(&src, &params, CANVAS, CANVAS, None, 32, None);
        for y in CANVAS.y0..CANVAS.y1 {
            for x in CANVAS.x0..CANVAS.x1 {
                assert_eq!(full_clamped.rgba(x, y), tiled_clamped.rgba(x, y), "clamped r={radius} T={threshold} {quality:?} at ({x}, {y})");
                assert_eq!(full_none.rgba(x, y), tiled_none.rgba(x, y), "none r={radius} T={threshold} {quality:?} at ({x}, {y})");
            }
        }
    }
}
