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
    let circle = |radius| mask(&|x, y| f32::from((x as i32 - 110).pow(2) + (y as i32 - 110).pow(2) < radius * radius));
    for (name, mask) in [
        ("stripe", stripe),
        ("spot", spot),
        ("gap", gap),
        ("circle, radius 60", circle(60)),
        ("circle, radius 85", circle(85)),
        ("faint", faint),
        ("ramp", ramp),
    ] {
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

/// The mask of the pixels `inside` accepts.
fn hard(inside: impl Fn(i32, i32) -> bool) -> Vec<f32> {
    (0..SIZE * SIZE).map(|i| f32::from(inside((i % SIZE) as i32, (i / SIZE) as i32))).collect()
}

/// The largest difference between `a` and `b` over the pixels `at` accepts.
fn difference(a: &[f32], b: &[f32], at: impl Fn(i32, i32) -> bool) -> f32 {
    (0..SIZE * SIZE).filter(|i| at((i % SIZE) as i32, (i / SIZE) as i32)).map(|i| (a[i] - b[i]).abs()).fold(0.0, f32::max)
}

/// Turns `mask` by a quarter turn.
fn turned(mask: &[f32]) -> Vec<f32> {
    (0..SIZE * SIZE).map(|i| mask[(SIZE - 1 - i % SIZE) * SIZE + i / SIZE]).collect()
}

/// A square that ends a pixel before the border of the canvas has its corner there rounded like any other.
#[test]
fn a_corner_beside_the_border_is_rounded() {
    for left in [1, 2] {
        let mut mask = hard(|x, y| (left..left + 100).contains(&x) && (60..160).contains(&y));
        for _ in 0..4 {
            for inverted in [false, true] {
                let mask: Vec<f32> = mask.iter().map(|v| if inverted { 1.0 - v } else { *v }).collect();
                let result = new_and_old(&mask, 100.0).0;
                let corners = (0..SIZE * SIZE).filter(|i| {
                    let (x, y) = (i % SIZE, i / SIZE);
                    let changes = |j: usize| (mask[j] >= 0.5) != (mask[*i] >= 0.5);
                    let own = (mask[*i] >= 0.5) != inverted;
                    own && (x > 0 && changes(i - 1) || x + 1 < SIZE && changes(i + 1)) && (y > 0 && changes(i - SIZE) || y + 1 < SIZE && changes(i + SIZE))
                });
                let gone: Vec<f32> = corners.map(|i| (result[i] - mask[i]).abs()).collect();
                assert_eq!(gone.len(), 4);
                assert!(gone.iter().all(|v| *v > 0.99), "{left} px from the border, inverted {inverted}: {gone:?}");
            }
            mask = turned(&mask);
        }
    }
}

/// Noise and teeth have no straight edge, though half of every blurred pixel is selected.
#[test]
fn noise_and_jagged_edges_are_smoothed_as_before() {
    let checkerboard = hard(|x, y| (x + y) % 2 == 0);
    let comb = hard(|x, y| y >= 110 + x % 2);
    for (name, mask) in [("checkerboard", checkerboard), ("comb", comb.clone()), ("comb, turned", turned(&comb))] {
        for amount in [25.0, 50.0, 100.0] {
            let (new, old) = new_and_old(&mask, amount);
            assert!(close(&new, &old), "{name}, Smooth {amount}");
        }
    }
}

/// A speck of one pixel close to a straight edge goes away as before, and a hole of one pixel fills up. The edge stays hard.
#[test]
fn a_speck_beside_a_straight_edge_goes_away() {
    for gap in 1..=3 {
        let speck = |x: i32, y: i32| x == 110 && y == 99 - gap;
        let plane = hard(|_, y| y >= 100);
        let mask = hard(|x, y| y >= 100 || speck(x, y));
        for inverted in [false, true] {
            let of = |v: &[f32]| -> Vec<f32> { v.iter().map(|v| if inverted { 1.0 - v } else { *v }).collect() };
            let input = of(&mask);
            for amount in [25.0, 50.0, 100.0] {
                let (new, old) = new_and_old(&input, amount);
                assert!(difference(&new, &old, speck) < 1e-3, "{gap} px apart, inverted {inverted}, Smooth {amount}");
                if amount == 100.0 {
                    assert!(difference(&new, &of(&plane), |_, _| true) < 1e-3, "{gap} px apart, inverted {inverted}");
                }
            }
        }
    }
}

#[test]
fn a_small_shape_touching_only_at_a_corner_stays_as_before() {
    let small = |x, y| (90..100).contains(&x) && (90..100).contains(&y);
    for inverted in [false, true] {
        let mask = hard(|x, y| (small(x, y) || ((100..200).contains(&x) && (100..200).contains(&y))) != inverted);
        for amount in [25.0, 50.0, 100.0] {
            let (new, old) = new_and_old(&mask, amount);
            assert!(difference(&new, &old, small) < 1e-3, "inverted {inverted}, Smooth {amount}");
        }
    }
}

/// Every side of a rectangle stays hard but for its rounded corners, the short ones too.
#[test]
fn the_short_sides_of_a_rectangle_stay_hard() {
    let upright = hard(|x, y| (90..130).contains(&x) && (10..210).contains(&y));
    for (amount, corner) in [(25.0, 8), (50.0, 16)] {
        let away = |v: i32, from: i32, to: i32| v < from - corner || (from + corner..to - corner).contains(&v) || v >= to + corner;
        let result = new_and_old(&upright, amount).0;
        assert!(difference(&result, &upright, |x, y| away(x, 90, 130) || away(y, 10, 210)) < 1e-3, "Smooth {amount}");
    }
    for amount in [25.0, 50.0, 100.0] {
        let horizontal = turned(&upright);
        let vertical_result = new_and_old(&upright, amount).0;
        let horizontal_result = new_and_old(&horizontal, amount).0;
        let midpoint = |x, y| (109..=110).contains(&x) && ((9..=10).contains(&y) || (209..=210).contains(&y));
        assert!(difference(&vertical_result, &upright, midpoint) < 1e-3, "Smooth {amount}: short side midpoints");
        assert!(difference(&horizontal_result, &turned(&vertical_result), |_, _| true) < 1e-3, "Smooth {amount}: a rectangle lying down is rounded the same");
    }
}

#[test]
fn a_wedge_apex_at_the_canvas_border_is_rounded() {
    for bottom in [90, SIZE as i32] {
        let mut mask = hard(|x, y| y >= (x - 110).abs() && y < bottom);
        let (mut x, mut y) = (110, 0);
        for _ in 0..4 {
            for inverted in [false, true] {
                let input: Vec<_> = mask.iter().map(|&v| if inverted { 1.0 - v } else { v }).collect();
                let (new, old) = new_and_old(&input, 100.0);
                let apex = y * SIZE + x;
                assert!((old[apex] - f32::from(inverted)).abs() < 1e-3);
                assert!((new[apex] - old[apex]).abs() < 1e-3, "apex ({x}, {y}), inverted {inverted}, bottom {bottom}");
            }
            mask = turned(&mask);
            (x, y) = (SIZE - 1 - y, x);
        }
    }
}

#[test]
fn inactive_smooth_leaves_the_read_and_output_bounds_alone() {
    for base in [RefineParams::default(), RefineParams { radius: 4.0, ..Default::default() }] {
        for amount in [0.0, 1.0, 7.0, 7.499] {
            let p = RefineParams { smooth: amount, ..base };
            assert_eq!(p.halo(), base.halo(), "Smooth {amount}");
            assert_eq!(p.spread(), base.spread(), "Smooth {amount}");
        }
        let p = RefineParams { smooth: 7.5, ..base };
        assert!(p.halo() > base.halo());
        assert!(p.spread() > base.spread());
    }
}
