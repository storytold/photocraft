//! Dust & Scratches keeps a difference of exactly Threshold levels and replaces a larger one.

use photocraft_color::ColorMode;
use photocraft_geom::Rect;

use crate::Ctx;
use crate::image::Image;
use crate::noise::median;

/// Filters one 5×5 block per `(background, speck)` pair, the speck in its centre, and checks
/// whether every speck is kept or becomes its background, the median of the block.
fn check(pairs: &[(f32, f32)], threshold: f32, kept: bool) {
    let rect = Rect::new(0, 0, pairs.len() as i32 * 5, 5);
    let mut img = Image::new(rect, 1);
    for (i, v) in img.data.iter_mut().enumerate() {
        let (x, y) = (i % (pairs.len() * 5), i / (pairs.len() * 5));
        let (background, speck) = pairs[x / 5];
        *v = if x % 5 == 2 && y == 2 { speck } else { background };
    }
    let ctx = Ctx { bounds: rect, mode: ColorMode::Grayscale, alpha: false };
    for radius in [1.0, 2.0] {
        let row = median(&img, Rect::new(0, 2, rect.x1, 3), radius, Some((threshold, &ctx)));
        for (block, &(background, speck)) in row.as_chunks::<5>().0.iter().zip(pairs) {
            let expected = if kept { speck } else { background };
            assert_eq!(block[2], expected, "background {background} speck {speck} threshold {threshold} radius {radius}");
        }
    }
}

/// Every pair of values `apart` steps from each other on a `0..=max` scale, darker and lighter
/// specks alike, with backgrounds `stride` steps apart.
fn pairs(max: u32, apart: u32, stride: usize) -> Vec<(f32, f32)> {
    let value = |v: u32| v as f32 / max as f32;
    (0..=max.saturating_sub(apart)).step_by(stride).flat_map(|low| [(value(low), value(low + apart)), (value(low + apart), value(low))]).collect()
}

#[test]
fn a_difference_of_exactly_the_threshold_is_kept() {
    for t in 0..=255u32 {
        // 8-bit levels, then the same levels stored as 16-bit samples.
        check(&pairs(255, t, 1), t as f32, true);
        check(&pairs(65535, t * 257, 257), t as f32, true);
    }
}

#[test]
fn threshold_zero_replaces_the_smallest_32_bit_difference() {
    let (background, speck) = (0.5, 0.5f32.next_up());
    check(&[(background, speck), (speck, background)], 0.0, false);
}

#[test]
fn a_larger_difference_is_replaced() {
    for t in 0..255u32 {
        check(&pairs(255, t + 1, 1), t as f32, false);
        // One 16-bit step past the threshold.
        check(&pairs(65535, t * 257 + 1, 257), t as f32, false);
    }
}
