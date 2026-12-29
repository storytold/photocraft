//! #31911: the built-in Shape Blur shapes have soft edges and stand upright, as library shapes do.

use photocraft_color::ColorMode;
use photocraft_geom::Rect;

use crate::blur2::shape_blur;
use crate::image::Image;
use crate::shape_blur::{Prepared, max_spans};
use crate::{BlurShape, Ctx};

const RADIUS: i32 = 5;
const SIDE: usize = 2 * RADIUS as usize + 1;

const SHAPES: [BlurShape; 9] = [
    BlurShape::Circle,
    BlurShape::Ring,
    BlurShape::Square,
    BlurShape::Diamond,
    BlurShape::Triangle,
    BlurShape::Hexagon,
    BlurShape::Star,
    BlurShape::Heart,
    BlurShape::Cross,
];

/// What a white dot becomes: the kernel as the user sees it, row by row from the top.
fn dot(shape: BlurShape) -> Vec<Vec<f32>> {
    let rect = Rect::new(-2 * RADIUS, -2 * RADIUS, 2 * RADIUS + 1, 2 * RADIUS + 1);
    let mut src = Image::new(rect, 1);
    let middle = src.data.len() / 2;
    src.data[middle] = 1.0;
    let ctx = Ctx { bounds: rect, mode: ColorMode::Grayscale, alpha: false };
    let out = Rect::new(-RADIUS, -RADIUS, RADIUS + 1, RADIUS + 1);
    shape_blur(&src, out, &ctx, RADIUS as f32, shape).chunks(SIDE).map(<[f32]>::to_vec).collect()
}

fn sums(kernel: &[Vec<f32>]) -> Vec<f32> {
    kernel.iter().map(|row| row.iter().sum()).collect()
}

/// How many separate stretches of `row` the shape covers.
fn stretches(row: &[f32]) -> usize {
    row.split(|v| *v == 0.0).filter(|stretch| !stretch.is_empty()).count()
}

#[test]
fn the_top_of_a_shape_stays_at_the_top() {
    let triangle = sums(&dot(BlurShape::Triangle));
    let widest = |rows: &[f32]| (0..SIDE).max_by(|a, b| rows[*a].total_cmp(&rows[*b])).unwrap();
    assert!(widest(&triangle) > SIDE / 2, "the base is below: {triangle:?}");

    let heart = dot(BlurShape::Heart);
    assert!(widest(&sums(&heart)) < SIDE / 2, "the lobes are above: {heart:?}");

    // One tip at the top, two at the bottom.
    let star = dot(BlurShape::Star);
    let covered: Vec<usize> = star.iter().map(|row| stretches(row)).filter(|n| *n > 0).collect();
    assert_eq!((covered.first(), covered.last()), (Some(&1), Some(&2)), "{star:?}");
}

#[test]
fn outlines_are_soft_and_the_weights_add_up_to_one() {
    for shape in SHAPES {
        let kernel = dot(shape);
        let total: f32 = sums(&kernel).iter().sum();
        assert!((total - 1.0).abs() < 1e-5, "{shape:?}: {total}");
        let full = kernel.iter().flatten().fold(0.0f32, |max, v| max.max(*v));
        let soft = kernel.iter().flatten().any(|v| *v > full * 0.01 && *v < full * 0.99);
        assert_eq!(soft, shape != BlurShape::Square, "{shape:?}: a square has no pixel it covers in part");
    }
}

/// The parts of a small ring are thinner than a pixel.
#[test]
fn a_ring_of_one_pixel_still_spreads_a_dot() {
    let rect = Rect::new(-2, -2, 3, 3);
    let mut src = Image::new(rect, 1);
    src.data[12] = 1.0;
    let ctx = Ctx { bounds: rect, mode: ColorMode::Grayscale, alpha: false };
    let out = shape_blur(&src, rect, &ctx, 1.0, BlurShape::Ring);
    assert!(out[7] > 0.0 && out[12] < out[7], "{out:?}");
}

/// The memory check before a run allows 20 bytes for each of `max_spans` runs.
#[test]
fn a_built_in_kernel_fits_into_what_the_memory_check_allows() {
    for shape in SHAPES {
        for radius in [5.0, 100.0, 1000.0] {
            let held = Prepared::new(radius, shape).held_bytes();
            assert!(held <= 20 * max_spans(2 * radius as usize + 1), "{shape:?} at {radius}: {held} bytes");
        }
    }
}
