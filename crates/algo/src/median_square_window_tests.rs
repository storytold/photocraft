//! Median includes the corners of the square and repeats pixels at the image boundary.

use super::*;
use photocraft_color::{ColorMode, PixelFormat, SampleType};

#[test]
fn median_matches_sorted_square_in_each_channel() {
    let bounds = Rect::new(-2, 3, 7, 11);
    for mode in [ColorMode::Grayscale, ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [SampleType::U8, SampleType::U16] {
            let mut source = Surface::new(PixelFormat::new(mode, depth, false));
            let values: Vec<_> = (0..bounds.width() as usize * bounds.height() as usize * source.channels())
                .map(|i| ((i * 197 + i * i * 31) % 997) as f32 / 996.0)
                .collect();
            source.try_write_region(bounds, &values).unwrap();
            for r in [1, 2, 5, 20] {
                let result = apply_in(&source, &FilterParams::Median { radius: r as f32 }, bounds, bounds, None, bounds);
                let mut samples = Vec::new();
                for y in bounds.y0..bounds.y1 {
                    for x in bounds.x0..bounds.x1 {
                        for c in 0..source.channels() {
                            samples.clear();
                            for dy in -r..=r {
                                for dx in -r..=r {
                                    let sx = (x + dx).clamp(bounds.x0, bounds.x1 - 1);
                                    let sy = (y + dy).clamp(bounds.y0, bounds.y1 - 1);
                                    samples.push(source.sample_channel(sx, sy, c));
                                }
                            }
                            samples.sort_unstable_by(f32::total_cmp);
                            assert_eq!(result.sample_channel(x, y, c), samples[samples.len() / 2], "{mode:?} {depth:?} r={r} ({x},{y}) c={c}");
                        }
                    }
                }
            }
        }
    }
}
