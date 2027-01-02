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

/// The memory check before a run allows 20 bytes for each of `max_spans` runs. From a radius of 512 both grow with the size.
#[test]
fn a_built_in_kernel_fits_into_what_the_memory_check_allows() {
    for shape in SHAPES {
        for radius in [5.0, 100.0, 512.0] {
            let held = Prepared::new(radius, shape).held_bytes();
            assert!(held <= 20 * max_spans(2 * radius as usize + 1), "{shape:?} at {radius}: {held} bytes");
        }
    }
}

/// A single row of RGBA pixels blurred with a shape of radius 1.
fn row(pixels: &[[f32; 4]], shape: BlurShape) -> Vec<[f32; 4]> {
    let rect = Rect::new(0, 0, pixels.len() as i32, 1);
    let mut src = Image::new(rect, 4);
    src.data = pixels.concat();
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: true };
    shape_blur(&src, rect, &ctx, 1.0, shape).chunks(4).map(|px| px.try_into().unwrap()).collect()
}

/// Bright red pixels out of the kernel's reach leave nothing behind in a black one, however low its alpha is.
#[test]
fn bright_pixels_out_of_reach_leave_no_trace() {
    for bright in [1.0, 786_432.0] {
        for alpha in [1.0, 1.0 / 65_535.0, 0.5f32.powi(20)] {
            let mut pixels = vec![[bright, 0.0, 0.0, 1.0]; 128];
            pixels.extend(vec![[bright * 0.7, 0.0, 0.0, 1.0]; 64]);
            pixels.push([0.5f32.powi(24), 0.0, 0.0, 1.0]);
            pixels.extend([[0.0; 4], [0.0; 4], [0.0, 0.0, 0.0, alpha], [0.0; 4]]);
            let red = row(&pixels, BlurShape::Triangle)[195][0];
            assert!(red.abs() < 1e-5, "{bright}, alpha {alpha}: {red}");
        }
    }
}

/// Samples the faster sums are used for (at most 16, alpha at least 1/70000) out of the kernel's reach leave no trace in a
/// nearly transparent black pixel, wherever the tile it is read from starts.
#[test]
fn samples_below_the_limits_leave_no_trace_from_any_tile_origin() {
    let alpha = 1.0 / 70_000.0;
    let mut pixels = vec![[16.0, 0.0, 0.0, 1.0]; 128];
    pixels.extend(vec![[11.0, 0.0, 0.0, 1.0]; 64]);
    pixels.push([0.5f32.powi(24), 0.0, 0.0, 1.0]);
    pixels.extend([[0.0; 4], [0.0; 4], [0.0, 0.0, 0.0, alpha], [0.0; 4]]);
    let target = 195;
    for shape in SHAPES {
        for origin in [0, 1, 7, 64, 128, 190, 192, 193] {
            let tile = &pixels[origin..];
            let rect = Rect::new(origin as i32, 0, pixels.len() as i32, 1);
            let mut src = Image::new(rect, 4);
            src.data = tile.concat();
            let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: true };
            let out = Rect::new(target, 0, target + 1, 1);
            let red = shape_blur(&src, out, &ctx, 1.0, shape)[0];
            assert!(red.abs() < 1e-5, "{shape:?}, tile from {origin}: {red}");
        }
    }
}

/// A square sums its rows in the order it always did: values that cancel each other out leave the same rest.
#[test]
fn a_square_is_the_one_it_was() {
    let rect = Rect::new(0, 0, 3, 3);
    let mut src = Image::new(rect, 1);
    src.data = [[1e20f32; 3], [-1e20; 3], [1.0; 3]].concat();
    let ctx = Ctx { bounds: rect, mode: ColorMode::Grayscale, alpha: false };
    let out = shape_blur(&src, rect, &ctx, 1.0, BlurShape::Square);
    assert!((out[4] - 1.0 / 3.0).abs() < 1e-6, "{out:?}");
}

/// Large shapes are sampled in detail near their outline only. That finds the whole outline, the end of the heart's cleft too.
#[test]
fn the_samples_left_out_are_far_from_the_outline() {
    use crate::blur2::shape_inside;
    use crate::shape_blur::coverage;
    let all = |inside: &dyn Fn(f32, f32) -> bool, side: usize, x: usize, y: usize| {
        let at = |p: usize, s: usize| (p as f32 + (s as f32 + 0.5) / 8.0) * 2.0 / side as f32 - 1.0;
        (0..64).filter(|s| inside(at(x, s % 8), at(y, s / 8))).count() as f32 / 64.0
    };
    for shape in SHAPES {
        let inside = shape_inside(shape);
        let (radius, side) = (100.0, 201);
        let mask = coverage(radius, &inside).unwrap();
        let missed = (0..side * side).find(|i| mask.data[*i] != all(&inside, side, i % side, i / side));
        assert_eq!(missed, None, "{shape:?}");
    }
    let (inside, side) = (shape_inside(BlurShape::Heart), 2001);
    let mask = coverage(1000.0, &inside).unwrap();
    for y in 0..side {
        assert_eq!(mask.data[y * side + 1000], all(&inside, side, 1000, y), "the cleft, row {y}");
    }
}
