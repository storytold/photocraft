//! Constrain Path Dragging (#13214): a dragged curve's two handles only change length. The expected handles are
//! measured in the reference application.

use super::*;

fn near(p: Point, expected: [f64; 2]) -> bool {
    dist(p, Point::new(expected[0], expected[1])) <= 1.0
}

/// The circle's top to right quarter: only the two handles facing each other change.
#[test]
fn a_constrained_drag_leaves_everything_outside_the_segment() {
    let k = 44.2;
    let mut circle = Subpath::polygon(&[(430.0, 70.0), (510.0, 150.0), (430.0, 230.0), (350.0, 150.0)]);
    for (knot, d) in circle.knots.iter_mut().zip([[k, 0.0], [0.0, k], [-k, 0.0], [0.0, -k]]) {
        *knot = Knot::smooth(knot.anchor, add(knot.anchor, [-d[0], -d[1]]), add(knot.anchor, d));
    }
    let before = Path::new(vec![circle]);
    let mut after = before.clone();
    bend_segment_constrained(&mut after, [0, 0], [20.0, -20.0]).unwrap();
    let knots = &mut after.subpaths[0].knots;
    assert!(near(knots[0].out_ctrl, [527.5, 70.0]) && near(knots[1].in_ctrl, [510.0, 52.5]), "{knots:?}");
    knots[0].out_ctrl = before.subpaths[0].knots[0].out_ctrl;
    knots[1].in_ctrl = before.subpaths[0].knots[1].in_ctrl;
    assert_eq!(after, before);
}

#[test]
fn handle_lengths_match_the_reference_at_every_handle_angle() {
    let (a, b) = (Point::new(400.0, 450.0), Point::new(700.0, 450.0));
    for (what, from, by, to) in [
        ("parallel", [[500.0, 350.0], [600.0, 550.0]], [0.0, -50.0], [[527.5, 322.5], [620.9, 529.1]]),
        ("almost parallel", [[500.0, 350.0], [600.0, 551.0]], [0.0, -50.0], [[527.5, 322.5], [621.0, 529.8]]),
        ("19.8 degrees", [[499.0, 351.0], [640.4, 576.7]], [0.0, -50.0], [[526.5, 323.5], [658.6, 537.9]]),
        ("21 degrees", [[499.0, 351.0], [643.1, 577.9]], [0.0, -50.0], [[392.0, 458.0], [750.1, 337.6]]),
        ("parallel, through the anchor", [[500.0, 350.0], [600.0, 550.0]], [-150.0, 60.0], [[354.7, 495.3], [490.1, 659.9]]),
        ("at an angle, through the anchor", [[420.0, 350.0], [680.0, 350.0]], [30.0, 0.0], [[460.0, 150.0], [720.0, 550.0]]),
        ("one retracted", [[400.0, 450.0], [620.0, 370.0]], [0.0, -50.0], [[400.0, 450.0], [592.1, 342.1]]),
        ("the other one retracted", [[480.0, 370.0], [700.0, 450.0]], [0.0, -50.0], [[507.9, 342.1], [700.0, 450.0]]),
        ("straight", [[400.0, 450.0], [700.0, 450.0]], [20.0, -50.0], [[420.0, 400.0], [720.0, 400.0]]),
    ] {
        let point = |p: [f64; 2]| Point::new(p[0], p[1]);
        let knots = vec![Knot::smooth(a, a, point(from[0])), Knot::smooth(b, point(from[1]), b)];
        let mut path = Path::new(vec![Subpath { closed: false, knots, op: PathOp::Combine }]);
        bend_segment_constrained(&mut path, [0, 0], by).unwrap();
        let knots = &path.subpaths[0].knots;
        assert!(near(knots[0].out_ctrl, to[0]) && near(knots[1].in_ctrl, to[1]), "{what}: {knots:?}");
    }
}
