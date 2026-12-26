//! Round Corners on any path (#9820): straight and curved segments, open and closed subpaths,
//! smooth anchors, the radius cap and bad radii.

use super::*;
use crate::shapes::{ellipse, polygon};
use photocraft_doc::PathOp;

/// The point at `t` of the cubic leaving `a` towards `b`.
fn at(a: &Knot, b: &Knot, t: f64) -> Point {
    eval(&[a.anchor, a.out_ctrl, b.in_ctrl, b.anchor], t)
}

/// Points along every segment of `sp`.
fn outline(sp: &Subpath, steps: usize) -> Vec<Point> {
    sp.segments().iter().flat_map(|c| (0..=steps).map(move |i| eval(c, i as f64 / steps as f64))).collect()
}

fn nearest(points: &[Point], p: Point) -> f64 {
    points.iter().map(|q| dist(*q, p)).fold(f64::INFINITY, f64::min)
}

fn k(anchor: (f64, f64), in_ctrl: (f64, f64), out_ctrl: (f64, f64)) -> Knot {
    Knot { anchor: Point::new(anchor.0, anchor.1), in_ctrl: Point::new(in_ctrl.0, in_ctrl.1), out_ctrl: Point::new(out_ctrl.0, out_ctrl.1), smooth: false }
}

/// A lens: two curves from (0, 0) to (100, 0), one bulging up and one down, meeting at two sharp
/// corner anchors.
fn lens() -> Path {
    Path::new(vec![Subpath {
        closed: true,
        knots: vec![k((0.0, 0.0), (30.0, 40.0), (30.0, -40.0)), k((100.0, 0.0), (70.0, -40.0), (70.0, 40.0))],
        op: PathOp::Combine,
    }])
}

#[test]
fn a_triangle_gets_one_circular_arc_per_corner() {
    let sharp = polygon(0.0, 0.0, 300.0, 300.0, 3, 1.0);
    let p = round_path_corners(&sharp, 20.0);
    let knots = &p.subpaths[0].knots;
    assert_eq!(knots.len(), 6, "two anchors per rounded corner");
    let verts: Vec<[f64; 2]> = sharp.subpaths[0].knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect();
    for i in 0..3 {
        let f = fillet(verts[(i + 2) % 3], verts[i], verts[(i + 1) % 3], 20.0).unwrap();
        // Every point of the arc is 20 px from the circle's centre (one cubic, within 0.1 px).
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let q = at(&knots[2 * i], &knots[2 * i + 1], t);
            let d = (q.x - f.centre[0]).hypot(q.y - f.centre[1]);
            assert!((d - 20.0).abs() < 0.1, "corner {i} t {t}: {d}");
        }
    }
    // The edges between the arcs stay straight.
    assert_eq!((knots[1].out_ctrl, knots[2].in_ctrl), (knots[1].anchor, knots[2].anchor));
}

#[test]
fn curved_segments_are_cut_on_the_curve_and_the_arc_meets_them_tangentially() {
    let sharp = lens();
    let p = round_path_corners(&sharp, 10.0);
    let sp = &p.subpaths[0];
    assert_eq!(sp.knots.len(), 4, "both corners rounded");
    let original = outline(&sharp.subpaths[0], 2000);
    for (i, knot) in sp.knots.iter().enumerate() {
        assert!(nearest(&original, knot.anchor) < 0.05, "anchor {i} lies on the original curve");
        // The curve arrives along the direction the arc leaves in (or the reverse at the arc's end).
        let (a, b) = if i % 2 == 0 {
            (knot.anchor.x - knot.in_ctrl.x, knot.anchor.y - knot.in_ctrl.y)
        } else {
            (knot.in_ctrl.x - knot.anchor.x, knot.in_ctrl.y - knot.anchor.y)
        };
        let (c, d) = if i % 2 == 0 {
            (knot.out_ctrl.x - knot.anchor.x, knot.out_ctrl.y - knot.anchor.y)
        } else {
            (knot.anchor.x - knot.out_ctrl.x, knot.anchor.y - knot.out_ctrl.y)
        };
        let cross = (a * d - b * c) / (a.hypot(b) * c.hypot(d));
        assert!(cross.abs() < 1e-6 && a * c + b * d > 0.0, "anchor {i}: the join is smooth ({cross})");
    }
    // The sharp tips are gone: the rounded outline stays clear of both corner points.
    let rounded = outline(sp, 2000);
    assert!(nearest(&rounded, Point::new(0.0, 0.0)) > 1.0);
    assert!(nearest(&rounded, Point::new(100.0, 0.0)) > 1.0);
    // Away from the corners the curves are untouched.
    assert!(nearest(&rounded, eval(&sharp.subpaths[0].segments()[0], 0.5)) < 0.1);
    assert!(nearest(&rounded, eval(&sharp.subpaths[0].segments()[1], 0.5)) < 0.1);
}

#[test]
fn smooth_anchors_stay_and_an_ellipse_is_unchanged() {
    let round = ellipse(0.0, 0.0, 200.0, 100.0);
    assert_eq!(round_path_corners(&round, 30.0), round);
    assert_eq!(roundable_corners(&round, 30.0), 0);
    let mut sharp = lens();
    sharp.subpaths[0].knots[0].smooth = true;
    let p = round_path_corners(&sharp, 10.0);
    assert_eq!(p.subpaths[0].knots.len(), 3, "only the corner anchor is rounded");
    assert_eq!(p.subpaths[0].knots[0].anchor, sharp.subpaths[0].knots[0].anchor);
}

#[test]
fn an_open_subpath_keeps_its_ends_and_rounds_its_inner_corners() {
    let open = Path::new(vec![Subpath::polyline(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (200.0, 100.0)])]);
    let p = round_path_corners(&open, 10.0);
    let knots = &p.subpaths[0].knots;
    assert!(!p.subpaths[0].closed);
    assert_eq!(knots.len(), 6, "two inner corners rounded, ends kept");
    assert_eq!(knots[0].anchor, Point::new(0.0, 0.0));
    assert_eq!(knots[5].anchor, Point::new(200.0, 100.0));
    assert_eq!(roundable_corners(&open, 10.0), 2);
}

#[test]
fn a_radius_too_large_is_capped_at_half_of_each_segment() {
    let square = Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 40.0), (0.0, 40.0)])]);
    let p = round_path_corners(&square, 1.0e9);
    let knots = &p.subpaths[0].knots;
    assert_eq!(knots.len(), 6, "the two short sides, cut at their midpoints, each lose their duplicate knot");
    assert!(knots.iter().all(|k| [k.anchor, k.in_ctrl, k.out_ctrl].iter().all(|q| q.x.is_finite() && q.y.is_finite())));
    // Every cut stays inside the square's outline, at most halfway along the shorter side.
    for knot in knots {
        assert!((-1e-9..=100.0 + 1e-9).contains(&knot.anchor.x) && (-1e-9..=40.0 + 1e-9).contains(&knot.anchor.y));
    }
    let corner = Point::new(0.0, 0.0);
    let cut = knots.iter().map(|k| dist(k.anchor, corner)).fold(f64::INFINITY, f64::min);
    assert!(cut <= 20.0 + 1e-6 && cut > 0.0, "{cut}");
    // The short sides are cut at their midpoints: no zero-length segment or duplicate knot is left, and the
    // arcs keep their tangent handles (a pill, not a chamfered hexagon).
    assert!(knots.windows(2).all(|w| dist(w[0].anchor, w[1].anchor) > 1e-6));
    for knot in knots {
        let handles = [dist(knot.anchor, knot.in_ctrl), dist(knot.anchor, knot.out_ctrl)];
        assert!(handles.iter().any(|h| *h > 1.0), "a knot keeps a curved handle: {knot:?}");
    }
    let pill = Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 40.0), (0.0, 40.0)])]);
    let rounded = round_path_corners(&pill, 20.0);
    let outline = outline(&rounded.subpaths[0], 200);
    // The left end is a half circle of radius 20 around (20, 20): its middle reaches x = 0.
    assert!(nearest(&outline, Point::new(0.0, 20.0)) < 0.2);
    assert!(nearest(&outline, Point::new(20.0 - 20.0 * 0.5_f64.sqrt(), 20.0 - 20.0 * 0.5_f64.sqrt())) < 0.2);
    let lens_capped = round_path_corners(&lens(), 1.0e9);
    assert!(lens_capped.subpaths[0].knots.iter().all(|k| k.anchor.x.is_finite() && k.anchor.y.is_finite()));
}

#[test]
fn zero_negative_and_nan_radii_change_nothing() {
    let sharp = lens();
    for r in [0.0, -5.0, f64::NAN] {
        assert_eq!(round_path_corners(&sharp, r), sharp, "{r}");
        assert_eq!(roundable_corners(&sharp, r), 0, "{r}");
    }
}

#[test]
fn subpath_operations_fill_rule_and_inversion_are_kept() {
    let mut path = Path::new(vec![
        Subpath::polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]),
        Subpath::polygon(&[(20.0, 20.0), (80.0, 20.0), (50.0, 80.0)]).with_op(PathOp::Subtract),
    ]);
    path.fill_rule = photocraft_doc::FillRule::EvenOdd;
    path.inverted = true;
    let p = round_path_corners(&path, 5.0);
    assert_eq!(p.subpaths.iter().map(|s| (s.op, s.closed)).collect::<Vec<_>>(), [(PathOp::Combine, true), (PathOp::Subtract, true)]);
    assert_eq!((p.fill_rule, p.inverted), (path.fill_rule, path.inverted));
    assert_eq!(p.subpaths[1].knots.len(), 6);
}

/// The centre and radius of the circle through `a`, `b` and `c`.
fn circle(a: Point, b: Point, c: Point) -> (Point, f64) {
    let d = 2.0 * (a.x * (b.y - c.y) + b.x * (c.y - a.y) + c.x * (a.y - b.y));
    let (a2, b2, c2) = (a.x * a.x + a.y * a.y, b.x * b.x + b.y * b.y, c.x * c.x + c.y * c.y);
    let centre = Point::new((a2 * (b.y - c.y) + b2 * (c.y - a.y) + c2 * (a.y - b.y)) / d, (a2 * (c.x - b.x) + b2 * (a.x - c.x) + c2 * (b.x - a.x)) / d);
    (centre, dist(centre, a))
}

#[test]
fn a_corner_between_curves_gets_the_requested_radius() {
    for r in [10.0, 20.0] {
        let p = round_path_corners(&lens(), r);
        let knots = &p.subpaths[0].knots;
        assert_eq!(knots.len(), 4);
        for i in [0, 2] {
            let (centre, radius) = circle(at(&knots[i], &knots[i + 1], 0.0), at(&knots[i], &knots[i + 1], 0.5), at(&knots[i], &knots[i + 1], 1.0));
            assert!((radius - r).abs() < r * 0.01, "corner {i} at r {r}: the arc has radius {radius}");
            for t in [0.25, 0.75] {
                let d = dist(at(&knots[i], &knots[i + 1], t), centre);
                assert!((d - r).abs() < r * 0.01, "corner {i} at r {r}, t {t}: {d}");
            }
        }
    }
}

#[test]
fn a_loop_whose_ends_meet_is_not_a_segment_shrunk_to_a_point() {
    // This curve crosses itself at (0, 112.5), at t = 0.25 and t = 0.75.
    let curl = [Point::new(-180.0, 0.0), Point::new(260.0, 200.0), Point::new(-260.0, 200.0), Point::new(180.0, 0.0)];
    let kept = sub(&curl, 0.25, 0.75);
    assert!(dist(kept[0], kept[3]) < 1e-9, "the kept part starts and ends at one point");
    assert!(!is_point(&kept), "but it is a loop, which a merge would drop");
    let p = Point::new(50.0, 20.0);
    assert!(is_point(&[p, p, p, p]));
}

#[test]
fn a_corner_between_a_line_and_a_curve_gets_the_requested_radius() {
    let path = Path::new(vec![Subpath {
        closed: false,
        knots: vec![k((-100.0, 0.0), (-100.0, 0.0), (-100.0, 0.0)), k((0.0, 0.0), (0.0, 0.0), (0.0, 60.0)), k((100.0, 100.0), (60.0, 100.0), (100.0, 100.0))],
        op: PathOp::Combine,
    }]);
    let r = 10.0;
    let p = round_path_corners(&path, r);
    let knots = &p.subpaths[0].knots;
    assert_eq!(knots.len(), 4);
    let (_, radius) = circle(at(&knots[1], &knots[2], 0.0), at(&knots[1], &knots[2], 0.5), at(&knots[1], &knots[2], 1.0));
    assert!((radius - r).abs() < r * 0.02, "the arc has radius {radius}");
    // The cut on the straight segment lies where the arc touches it, on the line.
    assert!(knots[1].anchor.y.abs() < 1e-9 && (knots[1].anchor.x + r).abs() < r * 0.5, "cut at {:?}", knots[1].anchor);
}

#[test]
fn an_arc_over_half_a_turn_keeps_the_solved_circle() {
    // The outgoing curve swings back past the incoming line, so the arc of radius 100 that touches
    // both turns through about 217 degrees.
    let path = Path::new(vec![Subpath {
        closed: false,
        knots: vec![
            k((-1000.0, 0.0), (-1000.0, 0.0), (-1000.0, 0.0)),
            k((0.0, 0.0), (0.0, 0.0), (23.0, 274.0)),
            k((899.0, -468.0), (-585.0, 321.0), (899.0, -468.0)),
        ],
        op: PathOp::Combine,
    }]);
    let r = 100.0;
    let p = round_path_corners(&path, r);
    let knots = &p.subpaths[0].knots;
    // The arc runs from the cut on the line (knot 1) to the cut on the curve (the knot before the last).
    let last = knots.len() - 2;
    assert!(last >= 2, "the corner is rounded: {knots:?}");
    let arc: Vec<Point> = (1..last).flat_map(|i| (0..=8).map(move |s| (i, s as f64 / 8.0))).map(|(i, t)| at(&knots[i], &knots[i + 1], t)).collect();
    // The arc touches the line, so its centre lies `r` from it, on the curve's side.
    let centre = Point::new(knots[1].anchor.x, r);
    assert!(knots[1].anchor.y.abs() < 1e-6, "the cut lies on the line: {:?}", knots[1].anchor);
    for q in &arc {
        let d = dist(*q, centre);
        assert!((d - r).abs() < r * 0.01, "an arc point {q:?} lies {d} from the centre");
    }
    // Over half a turn, the arc is drawn in quarter turns at most, and joins the curve smoothly.
    assert_eq!(last - 1, 3, "pieces of the arc: {knots:?}");
    let end = &knots[last];
    let (inc, outd) = ([end.anchor.x - end.in_ctrl.x, end.anchor.y - end.in_ctrl.y], [end.out_ctrl.x - end.anchor.x, end.out_ctrl.y - end.anchor.y]);
    let cos = (inc[0] * outd[0] + inc[1] * outd[1]) / (inc[0].hypot(inc[1]) * outd[0].hypot(outd[1]));
    assert!(cos > 0.999, "the arc meets the curve at an angle: cos {cos}");
}
