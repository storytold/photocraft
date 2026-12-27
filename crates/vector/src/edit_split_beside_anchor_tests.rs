//! #25563: where Add Anchor Point splits the path for a click on an anchor that is not shown.

use super::*;

fn square() -> Path {
    Path::new(vec![Subpath::polygon(&[(100.0, 300.0), (300.0, 300.0), (300.0, 500.0), (100.0, 500.0)])])
}

/// The anchor `add_anchor` puts there for a click at `p` on `knot`.
fn added(path: &Path, knot: [usize; 2], p: (f64, f64)) -> ([usize; 2], Point) {
    let (from, t) = split_beside_anchor(path, knot, Point::new(p.0, p.1), 0.5).unwrap();
    let mut path = path.clone();
    let [s, k] = add_anchor(&mut path, from, t).unwrap();
    ([s, k], path.subpaths[s].knots[k].anchor)
}

#[test]
fn a_click_splits_the_segment_it_is_nearest_to_and_a_tie_takes_the_arriving_one() {
    let near = |(at, p): ([usize; 2], Point), want: [usize; 2], x: f64, y: f64| {
        assert_eq!(at, want);
        assert!(dist(p, Point::new(x, y)) < 0.01, "{p:?} is not at ({x}, {y})");
    };
    near(added(&square(), [0, 1], (300.0, 300.0)), [0, 1], 299.5, 300.0);
    near(added(&square(), [0, 1], (296.0, 299.0)), [0, 1], 296.0, 300.0);
    near(added(&square(), [0, 1], (301.0, 304.0)), [0, 2], 300.0, 304.0);
    // The first knot of a closed subpath: the closing segment arrives at it.
    near(added(&square(), [0, 0], (100.0, 300.0)), [0, 4], 100.0, 300.5);
}

#[test]
fn the_ends_of_an_open_path_have_one_segment() {
    let line = Path::new(vec![Subpath::polyline(&[(400.0, 300.0), (700.0, 300.0)])]);
    assert_eq!(added(&line, [0, 0], (400.0, 300.0)).0, [0, 1]);
    assert!(added(&line, [0, 0], (398.0, 300.0)).1.x > 400.0);
    assert!(added(&line, [0, 1], (703.0, 300.0)).1.x < 700.0);
}

#[test]
fn an_anchor_without_a_segment_to_split_gives_none() {
    let p = Point::new(5.0, 5.0);
    let lone = Path::new(vec![Subpath { closed: true, ..Subpath::polyline(&[(5.0, 5.0)]) }]);
    let point = Path::new(vec![Subpath::polygon(&[(5.0, 5.0), (5.0, 5.0)])]);
    let broken = Path::new(vec![Subpath::polygon(&[(5.0, 5.0), (f64::NAN, f64::INFINITY)])]);
    for path in [&lone, &point, &broken] {
        assert_eq!(split_beside_anchor(path, [0, 0], p, 0.5), None);
    }
    for knot in [[0, 9], [3, 0]] {
        assert_eq!(split_beside_anchor(&square(), knot, p, 0.5), None);
    }
}
