//! Dust & Scratches takes its median over a square window; Median keeps its disc.

use super::*;
use photocraft_color::{ColorMode, PixelFormat, SampleType};

const W: i32 = 48;
const H: i32 = 32;

fn level(x: i32, y: i32) -> f32 {
    ((x * 73 + y * 151 + x * y * 37) % 256) as f32 / 255.0
}

/// Median of the window's samples, repeating the edge pixels outward.
fn expected(x: i32, y: i32, r: i32, inside: impl Fn(i32, i32) -> bool) -> f32 {
    let mut vals = Vec::new();
    for dy in -r..=r {
        for dx in -r..=r {
            if inside(dx, dy) {
                vals.push(level((x + dx).clamp(0, W - 1), (y + dy).clamp(0, H - 1)));
            }
        }
    }
    vals.sort_by(f32::total_cmp);
    vals[vals.len() / 2]
}

#[test]
fn dust_and_scratches_uses_a_square_window_and_median_a_disc() {
    let bounds = Rect::new(0, 0, W, H);
    let mut source = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for y in 0..H {
        for x in 0..W {
            source.write_pixel(x, y, &[level(x, y)]);
        }
    }
    for r in [1, 2, 5, 20] {
        let radius = r as f32;
        let dust = apply_in(&source, &FilterParams::DustAndScratches { radius, threshold: 0.0 }, bounds, bounds, None, bounds);
        let median = apply_in(&source, &FilterParams::Median { radius }, bounds, bounds, None, bounds);
        for y in 0..H {
            for x in 0..W {
                assert_eq!(dust.pixel(x, y)[0], expected(x, y, r, |_, _| true), "square, radius {r} at {x},{y}");
                assert_eq!(median.pixel(x, y)[0], expected(x, y, r, |dx, dy| dx * dx + dy * dy <= r * r + r), "disc, radius {r} at {x},{y}");
            }
        }
    }
}
