//! The Curvature Pen's curve on a finished path (#12698).

use photocraft_doc::{Path, Subpath};
use photocraft_geom::Point;

use crate::edit::{eval, move_anchors_curvature};

/// Dragging the last corner of a square into place gives the circle through the four anchors, not a pointed loop.
#[test]
fn a_curvature_drag_onto_a_circle_gives_the_circle() {
    let mut square = Subpath::polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 160.0)]);
    square.knots.iter_mut().for_each(|k| k.smooth = true);
    let mut path = Path::new(vec![square]);
    move_anchors_curvature(&mut path, &[[0, 3]], [0.0, -60.0]).unwrap();
    for segment in path.subpaths[0].segments() {
        for t in [0.25, 0.5, 0.75] {
            let p: Point = eval(&segment, t);
            let radius = (p.x - 50.0).hypot(p.y - 50.0);
            assert!((radius - 50.0 * 2f64.sqrt()).abs() < 0.5, "t={t} radius={radius}");
        }
    }
}
