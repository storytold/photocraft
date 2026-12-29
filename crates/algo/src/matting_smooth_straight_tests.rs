//! #31856: Smooth in Select and Mask rounds corners and leaves straight edges sharp. Values are 0 to 255.

use super::{RefineParams, refine_buffer};

const SIZE: usize = 220;
/// The selected square goes from this pixel to `SIZE - FROM`.
const FROM: usize = 60;

/// A hard square, refined with `params`; `inverted` makes it a hole.
fn square(params: &RefineParams, inverted: bool) -> Vec<i32> {
    let inside = |v: usize| (FROM..SIZE - FROM).contains(&v);
    let mask: Vec<f32> = (0..SIZE * SIZE).map(|i| f32::from((inside(i % SIZE) && inside(i / SIZE)) != inverted)).collect();
    refine_buffer(None, &mask, SIZE, SIZE, params).iter().map(|v| (v * 255.0).round() as i32).collect()
}

fn smooth(smooth: f32) -> RefineParams {
    RefineParams { smooth, ..Default::default() }
}

/// The pixel on the diagonal, `offset` pixels inside the top left corner.
fn diagonal(result: &[i32], offset: i32) -> i32 {
    let at = (FROM as i32 + offset) as usize;
    result[at * SIZE + at]
}

#[test]
fn a_straight_hard_edge_stays_hard() {
    for amount in [10.0, 25.0, 50.0, 100.0] {
        let result = square(&smooth(amount), false);
        let row = &result[SIZE / 2 * SIZE..][..SIZE];
        for (x, v) in row.iter().enumerate() {
            assert_eq!(*v, if (FROM..SIZE - FROM).contains(&x) { 255 } else { 0 }, "Smooth {amount}, x {x}");
        }
    }
}

#[test]
fn the_corner_follows_the_measured_rows() {
    for (amount, rows) in
        [(0.0, [0, 255, 255, 255, 255, 255]), (25.0, [0, 255, 255, 255, 255, 255]), (50.0, [0, 0, 178, 255, 255, 255]), (100.0, [0, 0, 0, 72, 221, 255])]
    {
        let result = square(&smooth(amount), false);
        for (offset, expected) in (-2..).step_by(2).zip(rows) {
            let found = diagonal(&result, offset);
            assert!((found - expected).abs() <= 4, "Smooth {amount}, {offset} px inside the corner: {found}, measured {expected}");
        }
    }
}

/// A hole is rounded as a square is: its corners fill up.
#[test]
fn an_inner_corner_fills_up_the_same_way() {
    let (outer, inner) = (square(&smooth(100.0), false), square(&smooth(100.0), true));
    assert!(outer.iter().zip(&inner).all(|(a, b)| (a + b - 255).abs() <= 1));
}

/// `mask` refined with Smooth on its own, and as Smooth together with another refinement that does nothing here.
fn new_and_old(mask: &[f32], amount: f32) -> (Vec<f32>, Vec<f32>) {
    let params = smooth(amount);
    // Contrast this small leaves the mask as it is, but Smooth is no longer the only refinement.
    let with_other = RefineParams { contrast: 1e-6, ..params };
    let refine = |params: &RefineParams| refine_buffer(None, mask, SIZE, SIZE, params);
    (refine(&params), refine(&with_other))
}

fn close(a: &[f32], b: &[f32]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3)
}

/// Stripes and spots smaller than the rounding, curves and soft masks were not measured: they stay as they were.
#[test]
fn thin_round_and_soft_shapes_are_smoothed_as_before() {
    let mask = |inside: &dyn Fn(usize, usize) -> f32| -> Vec<f32> { (0..SIZE * SIZE).map(|i| inside(i % SIZE, i / SIZE)).collect() };
    let stripe = mask(&|x, _| f32::from((100..110).contains(&x)));
    let spot = mask(&|x, y| f32::from((100..110).contains(&x) && (100..110).contains(&y)));
    let gap = mask(&|x, _| f32::from(!(100..110).contains(&x)));
    let faint = mask(&|_, _| 0.25);
    let ramp = mask(&|x, _| (x as f32 / SIZE as f32).clamp(0.01, 0.99));
    let circle = mask(&|x, y| f32::from((x as i32 - 110).pow(2) + (y as i32 - 110).pow(2) < 60 * 60));
    for (name, mask) in [("stripe", stripe), ("spot", spot), ("gap", gap), ("circle", circle), ("faint", faint), ("ramp", ramp)] {
        for amount in [25.0, 50.0, 100.0] {
            let (new, old) = new_and_old(&mask, amount);
            assert!(close(&new, &old), "{name}, Smooth {amount}");
        }
    }
}

/// A small shape next to a large one is not rounded away with its corners.
#[test]
fn a_small_shape_beside_a_large_one_stays_as_before() {
    let inside = |v: usize| (FROM..SIZE - FROM).contains(&v);
    let small = |x: usize, y: usize| (175..185).contains(&x) && (105..115).contains(&y);
    let mask: Vec<f32> = (0..SIZE * SIZE).map(|i| (i % SIZE, i / SIZE)).map(|(x, y)| f32::from((inside(x) && inside(y)) || small(x, y))).collect();
    for amount in [25.0, 50.0, 100.0] {
        let (new, old) = new_and_old(&mask, amount);
        for y in 100..120 {
            let row = y * SIZE + 170..y * SIZE + 190;
            assert!(close(&new[row.clone()], &old[row]), "Smooth {amount}, row {y}");
        }
        let edge = &new[SIZE / 2 * SIZE + SIZE - FROM - 1..][..2];
        assert!(close(edge, &[1.0, 0.0]), "the large one keeps its edge: {edge:?}");
    }
}

/// A stripe that comes out of a large shape is not cut off from it.
#[test]
fn a_stripe_stays_attached_to_a_large_shape() {
    let inside = |v: usize| (FROM..SIZE - FROM).contains(&v);
    let mask: Vec<f32> = (0..SIZE * SIZE)
        .map(|i| (i % SIZE, i / SIZE))
        .map(|(x, y)| f32::from((inside(x) && inside(y)) || (x >= SIZE - FROM && (105..115).contains(&y))))
        .collect();
    let (new, _) = new_and_old(&mask, 100.0);
    assert!((SIZE / 2..SIZE).all(|x| new[110 * SIZE + x] == 1.0));
}

/// An edge in any direction stays hard, also where it meets the border of the canvas.
#[test]
fn a_tilted_edge_stays_hard() {
    for (dx, dy) in [(5, 2), (1, 1), (1, 4), (-3, 5), (9, 1)] {
        let half = (dx + dy) * SIZE as i32 / 2;
        let mask: Vec<f32> = (0..SIZE * SIZE).map(|i| ((i % SIZE) as i32, (i / SIZE) as i32)).map(|(x, y)| f32::from(dx * x + dy * y < half)).collect();
        for amount in [25.0, 50.0, 100.0] {
            assert!(close(&new_and_old(&mask, amount).0, &mask), "{dx} {dy}, Smooth {amount}");
        }
    }
}
