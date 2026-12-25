//! A Curvature Pen corner point splits the curve of a finished path (#12699).

use photocraft_doc::{Knot, Path, Subpath};

use crate::edit::{move_anchors_curvature, toggle_curvature_point};

/// The path the Curvature Pen draws through `points`.
fn drawn(points: &[(f64, f64)]) -> Path {
    let mut sub = Subpath::polyline(points);
    sub.knots.iter_mut().for_each(|k| k.smooth = true);
    let mut path = Path::new(vec![sub]);
    move_anchors_curvature(&mut path, &[[0, 0]], [0.0, 0.0]).unwrap();
    path
}

/// Each side of the corner is the curve of its anchors drawn alone, also after an anchor is dragged; a second toggle gives the first curve back.
#[test]
fn a_corner_splits_the_curve_into_two_runs() {
    let points = [(100.0, 300.0), (250.0, 150.0), (400.0, 300.0), (550.0, 150.0), (700.0, 300.0)];
    let smooth = drawn(&points);
    let mut path = smooth.clone();
    let handles = |knots: &[Knot]| knots.iter().map(|k| (k.in_ctrl, k.out_ctrl)).collect::<Vec<_>>();
    let split = |points: &[(f64, f64)]| {
        let (left, right) = (drawn(&points[..3]).subpaths[0].knots.clone(), drawn(&points[2..]).subpaths[0].knots.clone());
        let mut want = handles(&left);
        want[2].1 = right[0].out_ctrl;
        want.extend(handles(&right[1..]));
        want
    };

    toggle_curvature_point(&mut path, [0, 2]).unwrap();
    assert_eq!(handles(&path.subpaths[0].knots), split(&points));
    toggle_curvature_point(&mut path, [0, 2]).unwrap();
    assert_eq!(path, smooth);

    toggle_curvature_point(&mut path, [0, 2]).unwrap();
    move_anchors_curvature(&mut path, &[[0, 1]], [0.0, 40.0]).unwrap();
    let mut moved = points;
    moved[1].1 += 40.0;
    assert_eq!(handles(&path.subpaths[0].knots), split(&moved));
}
