//! Operations of the subpaths of a Work Path made from a selection (#29303).

use super::*;

const W: usize = 40;
const H: usize = 30;

/// The operations of the Work Path of the selection `value(x, y)`.
fn ops(value: impl Fn(usize, usize) -> f32) -> Vec<PathOp> {
    let rect = Rect::new(0, 0, W as i32, H as i32);
    let mask: Vec<f32> = (0..W * H).map(|i| value(i % W, i / W)).collect();
    let mut path = trace_mask(&mask, rect, 0.0, 2.0);
    set_work_path_ops(&mut path, &mask, rect);
    path.subpaths.iter().map(|s| s.op).collect()
}

fn inside(x: usize, y: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> f32 {
    if x >= x0 && x < x1 && y >= y0 && y < y1 { 1.0 } else { 0.0 }
}

#[test]
fn one_rectangle_combines() {
    assert_eq!(ops(|x, y| inside(x, y, 10, 10, 30, 20)), [PathOp::Combine]);
    assert_eq!(ops(|_, _| 1.0), [PathOp::Combine]);
    assert_eq!(ops(|x, y| inside(x, y, 5, 5, 7, 7)), [PathOp::Combine]);
    // Anti-aliased edges between pixels.
    let partial = |v: usize, a: usize, b: usize| {
        if v == a || v == b {
            0.6
        } else if v > a && v < b {
            1.0
        } else {
            0.0
        }
    };
    assert_eq!(ops(|x, y| partial(x, 10, 30) * partial(y, 10, 20)), [PathOp::Combine]);
}

#[test]
fn every_other_selection_excludes() {
    let circle = |x: usize, y: usize| {
        let (dx, dy) = (x as f32 - 20.0, y as f32 - 15.0);
        if dx * dx + dy * dy <= 100.0 { 1.0 } else { 0.0 }
    };
    assert_eq!(ops(circle), [PathOp::Exclude]);
    assert_eq!(ops(|x, y| circle(x, y) - inside(x, y, 17, 12, 23, 18)), [PathOp::Exclude; 2]);
    assert_eq!(ops(|x, y| inside(x, y, 3, 3, 13, 13) + inside(x, y, 20, 15, 35, 25)), [PathOp::Exclude; 2]);
    assert_eq!(ops(|x, y| inside(x, y, 10, 10, 30, 20) * 0.75), [PathOp::Exclude]);
    // A 16-bit or float selection can be just short of full.
    assert_eq!(ops(|x, y| inside(x, y, 10, 10, 30, 20) * 0.999), [PathOp::Exclude]);
    // A soft edge several pixels wide.
    let ramp = |v: usize, n: usize| (v.min(n - 1 - v) as f32 / 8.0).min(1.0);
    assert_eq!(ops(|x, y| ramp(x, W) * ramp(y, H)), [PathOp::Exclude]);
}
