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
