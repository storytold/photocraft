//! #29302: a selection becomes a work path with few anchors, all on whole pixels, that stays near its outline.

use std::f64::consts::TAU;

use super::*;
use crate::shapes;

const RECT: Rect = Rect { x0: 0, y0: 0, x1: 400, y1: 300 };

fn polygon(points: &[P]) -> Path {
    Path::new(vec![Subpath { closed: true, knots: points.iter().map(|p| Knot::corner(p.0, p.1)).collect(), op: PathOp::Combine }])
}

/// The pixels `path` selects, with soft edges or without.
fn mask(path: &Path, soft: bool) -> Vec<f32> {
    let cov = crate::path_coverage(path, RECT);
    if soft { cov } else { cov.into_iter().map(|v| if v >= 0.5 { 1.0 } else { 0.0 }).collect() }
}

fn star() -> Vec<P> {
    let point = |i: usize| {
        let (r, a) = (if i.is_multiple_of(2) { 100.0 } else { 40.0 }, TAU * i as f64 / 10.0 - TAU / 4.0);
        (200.0 + r * a.cos(), 150.0 + r * a.sin())
    };
    (0..10).map(point).collect()
}

fn anchors(path: &Path) -> Vec<P> {
    path.subpaths.iter().flat_map(|s| &s.knots).map(|k| (k.anchor.x, k.anchor.y)).collect()
}

/// Points along the whole path.
fn along(path: &Path) -> Vec<P> {
    let of = |s: &Subpath| -> Vec<P> {
        s.segments().iter().flat_map(|c| (0..64).map(|i| bezier(&[0, 1, 2, 3].map(|k| (c[k].x, c[k].y)), f64::from(i) / 64.0)).collect::<Vec<_>>()).collect()
    };
    path.subpaths.iter().flat_map(of).collect()
}

fn area(cov: &[f32]) -> f64 {
    cov.iter().map(|v| f64::from(*v)).sum()
}

#[test]
fn straight_sides_need_an_anchor_at_each_corner_and_hardly_more() {
    let triangle = vec![(100.0, 60.0), (300.0, 60.0), (200.0, 240.0)];
    let diamond = vec![(200.0, 50.0), (300.0, 150.0), (200.0, 250.0), (100.0, 150.0)];
    let hexagon: Vec<P> = (0..6).map(|i| (200.0 + 90.0 * (TAU * f64::from(i) / 6.0).cos(), 150.0 + 90.0 * (TAU * f64::from(i) / 6.0).sin())).collect();
    // Teeth narrower than the stretch a corner is looked for over.
    let mut comb = vec![(150.0, 140.0), (100.0, 140.0)];
    comb.extend((0..5).flat_map(|i| [(0.0, 100.0), (0.0, 50.0), (4.0, 50.0), (4.0, 100.0)].map(|p| (100.0 + 10.0 * f64::from(i) + p.0, p.1))).skip(1));
    comb.push((150.0, 100.0));
    for (name, shape, most) in [("triangle", triangle, 5), ("diamond", diamond, 5), ("star", star(), 12), ("hexagon", hexagon, 8), ("comb", comb, 24)] {
        for soft in [true, false] {
            let path = trace_outline(&mask(&polygon(&shape), soft), RECT, 0.0, 2.0);
            let got = anchors(&path);
            assert!((shape.len()..=most).contains(&got.len()), "{name}, soft {soft}: {got:?}");
            for corner in &shape {
                assert!(got.iter().any(|a| len(sub(*a, *corner)) <= 2.5), "{name}, soft {soft}: no anchor at {corner:?} in {got:?}");
            }
            for p in along(&path) {
                let off = shape.iter().zip(shape.iter().cycle().skip(1)).map(|(a, b)| segment_distance(p, *a, *b)).fold(f64::MAX, f64::min);
                assert!(off <= 2.0, "{name}, soft {soft}: {p:?} is {off} px from the outline");
            }
        }
    }
    // The second is so thin that no search tells its corners apart.
    for h in [57.0, 2.0] {
        let rect = trace_outline(&mask(&shapes::rect(40.0, 30.0, 101.0, h), true), RECT, 0.0, 2.0);
        let mut got = anchors(&rect);
        got.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(got, [(40.0, 30.0), (40.0, 30.0 + h), (141.0, 30.0), (141.0, 30.0 + h)]);
    }
}

#[test]
fn a_circle_gets_the_same_few_anchors_with_soft_edges_and_without() {
    let circle = shapes::ellipse(100.0, 50.0, 200.0, 200.0);
    let [soft, hard] = [true, false].map(|soft| trace_outline(&mask(&circle, soft), RECT, 0.0, 2.0));
    assert!(anchors(&soft).len().abs_diff(anchors(&hard).len()) <= 2 && anchors(&hard).len() <= 8, "{:?}, {:?}", anchors(&soft), anchors(&hard));
    for p in along(&soft).into_iter().chain(along(&hard)) {
        assert!((len(sub(p, (200.0, 150.0))) - 100.0).abs() <= 2.0, "{p:?}");
    }
    assert!(soft.subpaths[0].knots.iter().all(|k| k.smooth), "a round outline has no corners");
}

/// The turns of a decagon are too blunt for corners. Making the one where the outline starts smooth must not bulge it.
#[test]
fn blunt_corners_stay_near_the_outline() {
    let decagon: Vec<P> = (0..10).map(|i| TAU * f64::from(i) / 10.0 - TAU / 4.0).map(|a| (200.0 + 100.0 * a.cos(), 150.0 + 100.0 * a.sin())).collect();
    for soft in [true, false] {
        let path = trace_outline(&mask(&polygon(&decagon), soft), RECT, 0.0, 2.0);
        for p in along(&path) {
            let off = decagon.iter().zip(decagon.iter().cycle().skip(1)).map(|(a, b)| segment_distance(p, *a, *b)).fold(f64::MAX, f64::min);
            assert!(off <= 2.0, "soft {soft}: {p:?} is {off} px from the outline: {:?}", anchors(&path));
        }
    }
}

#[test]
fn every_anchor_is_on_a_whole_pixel_at_every_tolerance() {
    let mut ring = shapes::ellipse(20.3, 30.6, 150.0, 120.0);
    ring.subpaths.push(shapes::ellipse(60.2, 60.4, 60.0, 50.0).subpaths.remove(0).with_op(PathOp::Subtract));
    ring.subpaths.extend(polygon(&star().iter().map(|p| (p.0 + 90.4, p.1 + 40.2)).collect::<Vec<_>>()).subpaths);
    for soft in [true, false] {
        let mask = mask(&ring, soft);
        for tolerance in [0.5, 1.0, 2.0, 5.0, 10.0] {
            let path = trace_outline(&mask, RECT, 0.0, tolerance);
            assert_eq!(path.subpaths.len(), 3);
            assert!(anchors(&path).iter().all(|a| a.0.fract() == 0.0 && a.1.fract() == 0.0), "tolerance {tolerance}, soft {soft}");
            let (before, after) = (area(&mask), area(&crate::path_coverage(&path, RECT)));
            assert!((after / before - 1.0).abs() < 0.06, "tolerance {tolerance}, soft {soft}: {before} px became {after}");
        }
    }
}

/// Selections no wider than the tolerance do not collapse.
#[test]
fn a_pixel_and_thin_lines_keep_their_area() {
    let slanted = polygon(&[(50.0, 50.0), (52.0, 49.0), (150.0, 99.0), (148.0, 100.0)]);
    for (name, shape) in [
        ("one pixel", shapes::rect(10.0, 10.0, 1.0, 1.0)),
        ("one row", shapes::rect(10.0, 10.0, 90.0, 1.0)),
        ("two columns", shapes::rect(10.0, 10.0, 2.0, 60.0)),
        ("a small square", shapes::rect(10.0, 10.0, 6.0, 6.0)),
        ("a slanted line", slanted),
        ("a dot", shapes::ellipse(10.0, 10.0, 7.0, 7.0)),
    ] {
        let mask = mask(&shape, false);
        for tolerance in [0.5, 2.0, 10.0] {
            let path = trace_outline(&mask, RECT, 0.0, tolerance);
            let (before, after) = (area(&mask), area(&crate::path_coverage(&path, RECT)));
            assert!((after / before - 1.0).abs() < 0.3, "{name} at tolerance {tolerance}: {before} px became {after}: {:?}", anchors(&path));
        }
    }
}

/// A value of exactly one half puts several points of the contour on one pixel centre, also at the loop's start and end.
#[test]
fn the_pixels_own_outline_keeps_its_corner_where_the_contour_repeats_a_point() {
    let path = trace_outline(&[0.5, 1.0], Rect::new(0, 0, 1, 2), 0.0, 10.0);
    let mut got = anchors(&path);
    got.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(got, [(0.0, 1.0), (0.0, 2.0), (1.0, 1.0), (1.0, 2.0)]);
}
