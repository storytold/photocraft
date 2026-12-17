//! #14295: Define Custom Shape stores nothing for a path with no area. A single anchor or a straight
//! line is refused with the reference's alert text; a path that only subtracts is refused with no
//! alert (the menu does nothing). A 1×1 square still works.

use photocraft_doc::{Knot, Path, PathOp, Subpath};
use photocraft_geom::Point;
use serde_json::json;

use super::{EMPTY_PATH, ShapeRefusal, define_custom_shape_refusal};
use crate::Session;

fn with_work_path(path: Path) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
    s.edit("path", |doc, _| {
        doc.work_path = Some(path);
        Ok(())
    })
    .unwrap();
    s
}

fn stored(s: &Session) -> usize {
    s.edit_state.custom_shapes.len()
}

fn refused_as_empty(path: Path) {
    let mut s = with_work_path(path);
    assert_eq!(define_custom_shape_refusal(&s, None), Some(ShapeRefusal::Empty), "the menu shows the alert");
    let err = s.execute("edit.defineCustomShape", json!({"name": "Nothing"})).unwrap_err();
    assert_eq!(err.to_string(), EMPTY_PATH);
    assert_eq!(stored(&s), 0);
}

#[test]
fn a_single_anchor_is_refused_with_the_alert() {
    refused_as_empty(Path::new(vec![Subpath { closed: false, knots: vec![Knot::corner(40.0, 30.0)], op: PathOp::Combine }]));
}

#[test]
fn a_closed_path_of_three_points_on_a_line_is_refused() {
    refused_as_empty(Path::new(vec![Subpath::polygon(&[(10.0, 10.0), (60.0, 35.0), (110.0, 60.0)])]));
}

#[test]
fn a_straight_open_line_is_refused() {
    refused_as_empty(Path::new(vec![Subpath::polyline(&[(15.0, 90.0), (140.0, 20.0)])]));
}

/// #23968: two separate straight segments enclose nothing each, though their pooled points are not
/// collinear: refused.
#[test]
fn two_parallel_lines_are_refused() {
    refused_as_empty(Path::new(vec![Subpath::polyline(&[(10.0, 20.0), (100.0, 20.0)]), Subpath::polyline(&[(10.0, 60.0), (100.0, 60.0)])]));
}

/// #23968: an X of two open two-point subpaths encloses nothing.
#[test]
fn an_x_of_two_lines_is_refused() {
    refused_as_empty(Path::new(vec![Subpath::polyline(&[(10.0, 10.0), (100.0, 100.0)]), Subpath::polyline(&[(10.0, 100.0), (100.0, 10.0)])]));
}

/// #23968: a straight line beside a triangle stores for the triangle's area.
#[test]
fn a_line_beside_a_triangle_is_stored() {
    let mut s =
        with_work_path(Path::new(vec![Subpath::polyline(&[(10.0, 100.0), (100.0, 100.0)]), Subpath::polygon(&[(10.0, 10.0), (90.0, 10.0), (50.0, 80.0)])]));
    assert_eq!(define_custom_shape_refusal(&s, None), None);
    s.execute("edit.defineCustomShape", json!({"name": "Tri"})).unwrap();
    assert_eq!(stored(&s), 1);
}

/// #23968 review: a non-finite coordinate in a later subpath is refused even when an earlier
/// subpath encloses area (the scan must not stop at the first subpath with area), in either order.
#[test]
fn a_non_finite_later_subpath_is_refused_after_a_finite_rectangle() {
    let nan = Subpath::polygon(&[(f64::NAN, 5.0), (40.0, 5.0), (40.0, 40.0)]);
    let rect = Subpath::polygon(&[(5.0, 5.0), (50.0, 5.0), (50.0, 50.0), (5.0, 50.0)]);
    for subpaths in [vec![rect.clone(), nan.clone()], vec![nan, rect]] {
        refused_as_empty(Path::new(subpaths));
    }
}

#[test]
fn a_path_that_only_subtracts_does_nothing() {
    let mut sub = Subpath::polygon(&[(20.0, 20.0), (80.0, 20.0), (80.0, 70.0), (20.0, 70.0)]);
    sub.op = PathOp::Subtract;
    let mut s = with_work_path(Path::new(vec![sub]));
    assert_eq!(define_custom_shape_refusal(&s, None), Some(ShapeRefusal::SubtractOnly), "the menu shows nothing");
    assert!(s.execute("edit.defineCustomShape", json!({"name": "Hole"})).is_err());
    assert_eq!(stored(&s), 0);
}

#[test]
fn a_one_pixel_square_is_still_stored() {
    let mut s = with_work_path(Path::new(vec![Subpath::polygon(&[(30.0, 30.0), (31.0, 30.0), (31.0, 31.0), (30.0, 31.0)])]));
    assert_eq!(define_custom_shape_refusal(&s, None), None);
    s.execute("edit.defineCustomShape", json!({"name": "Dot"})).unwrap();
    let shape = &s.edit_state.custom_shapes[0];
    assert_eq!(shape.name, "Dot");
    let (x0, y0, x1, y1) = shape.path.control_bounds().unwrap();
    assert_eq!((x1 - x0, y1 - y0), (1.0, 1.0));
}

#[test]
fn a_shape_with_area_opens_the_dialog() {
    let s = with_work_path(Path::new(vec![Subpath::polygon(&[(10.0, 10.0), (90.0, 10.0), (50.0, 80.0)])]));
    assert_eq!(define_custom_shape_refusal(&s, None), None);
}

/// A bow tie's signed areas cancel, but its two triangles are filled: it is a shape (CodeRabbit on #16238).
#[test]
fn a_self_crossing_bow_tie_is_stored() {
    let mut s = with_work_path(Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (10.0, 10.0), (0.0, 10.0), (10.0, 0.0)])]));
    assert_eq!(define_custom_shape_refusal(&s, None), None);
    s.execute("edit.defineCustomShape", json!({"name": "Bow"})).unwrap();
    assert_eq!(stored(&s), 1);
}

/// A closed path of two anchors keeps its old behaviour: it is stored (not measured).
#[test]
fn a_closed_two_anchor_path_keeps_being_stored() {
    let mut s = with_work_path(Path::new(vec![Subpath { closed: true, knots: vec![Knot::corner(10.0, 10.0), Knot::corner(20.0, 20.0)], op: PathOp::Combine }]));
    assert_eq!(define_custom_shape_refusal(&s, None), None);
    s.execute("edit.defineCustomShape", json!({"name": "Two"})).unwrap();
    assert_eq!(stored(&s), 1);
}

/// A closed two-anchor subpath doesn't switch the check off for the rest of the path.
#[test]
fn a_closed_two_anchor_subpath_does_not_hide_a_line_of_points() {
    refused_as_empty(Path::new(vec![
        Subpath { closed: false, knots: vec![Knot::corner(40.0, 40.0)], op: PathOp::Combine },
        Subpath { closed: true, knots: vec![Knot::corner(10.0, 10.0), Knot::corner(20.0, 20.0)], op: PathOp::Combine },
    ]));
}

/// A thin rectangle has area, however narrow (CodeRabbit on #16238).
#[test]
fn a_very_thin_rectangle_is_stored() {
    let mut s = with_work_path(Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (10.0, 0.0), (10.0, 0.000_000_5), (0.0, 0.000_000_5)])]));
    assert_eq!(define_custom_shape_refusal(&s, None), None);
    s.execute("edit.defineCustomShape", json!({"name": "Thin"})).unwrap();
    assert_eq!(stored(&s), 1);
}

/// A long thin rectangle has area too: the tolerance follows the size of the coordinates, not the length of the line
/// (CodeRabbit on #16238).
#[test]
fn a_long_very_thin_rectangle_is_stored() {
    let mut s = with_work_path(Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (1000.0, 0.0), (1000.0, 0.000_000_5), (0.0, 0.000_000_5)])]));
    assert_eq!(define_custom_shape_refusal(&s, None), None);
    s.execute("edit.defineCustomShape", json!({"name": "Long"})).unwrap();
    assert_eq!(stored(&s), 1);
}

/// The same rectangle far from the origin: the tolerance is a few units in the last place of the coordinates, so it stays
/// below a width of 5e-7 even at x = 1,000,000 (CodeRabbit on #16238).
#[test]
fn a_thin_rectangle_far_from_the_origin_is_stored() {
    let x = 1_000_000.0;
    let mut s = with_work_path(Path::new(vec![Subpath::polygon(&[(x, 0.0), (x + 1000.0, 0.0), (x + 1000.0, 0.000_000_5), (x, 0.000_000_5)])]));
    assert_eq!(define_custom_shape_refusal(&s, None), None);
    s.execute("edit.defineCustomShape", json!({"name": "Far"})).unwrap();
    assert_eq!(stored(&s), 1);
}

/// Anchors on a line whose handles bulge enclose area, though the flattening keeps only the end points of a shallow curve
/// (CodeRabbit on #16238).
#[test]
fn collinear_anchors_with_bulging_handles_are_stored() {
    let knot = |x: f64, out: Option<(f64, f64)>, inn: Option<(f64, f64)>| {
        let anchor = Point::new(x, 0.0);
        let at = |c: Option<(f64, f64)>| c.map_or(anchor, |(cx, cy)| Point::new(cx, cy));
        Knot { anchor, in_ctrl: at(inn), out_ctrl: at(out), smooth: false }
    };
    let knots = vec![knot(0.0, Some((10.0 / 3.0, 0.01)), None), knot(10.0, None, Some((20.0 / 3.0, 0.01))), knot(5.0, None, None)];
    let mut s = with_work_path(Path::new(vec![Subpath { closed: true, knots, op: PathOp::Combine }]));
    assert_eq!(define_custom_shape_refusal(&s, None), None);
    s.execute("edit.defineCustomShape", json!({"name": "Bulge"})).unwrap();
    assert_eq!(stored(&s), 1);
}

/// A path that only intersects keeps being stored: its behaviour isn't measured.
#[test]
fn an_intersect_only_collinear_path_keeps_being_stored() {
    let mut sub = Subpath::polygon(&[(10.0, 10.0), (60.0, 35.0), (110.0, 60.0)]);
    sub.op = PathOp::Intersect;
    let mut s = with_work_path(Path::new(vec![sub]));
    assert_eq!(define_custom_shape_refusal(&s, None), None);
    s.execute("edit.defineCustomShape", json!({"name": "Cut"})).unwrap();
    assert_eq!(stored(&s), 1);
}

#[test]
fn separate_straight_lines_are_refused() {
    refused_as_empty(Path::new(vec![Subpath::polyline(&[(10.0, 10.0), (100.0, 10.0)]), Subpath::polyline(&[(10.0, 50.0), (100.0, 50.0)])]));
    refused_as_empty(Path::new(vec![Subpath::polyline(&[(10.0, 10.0), (90.0, 90.0)]), Subpath::polyline(&[(10.0, 90.0), (90.0, 10.0)])]));
}

#[test]
fn a_line_beside_a_triangle_is_stored() {
    let mut s =
        with_work_path(Path::new(vec![Subpath::polyline(&[(10.0, 100.0), (150.0, 100.0)]), Subpath::polygon(&[(10.0, 10.0), (90.0, 10.0), (50.0, 80.0)])]));
    assert_eq!(define_custom_shape_refusal(&s, None), None);
    s.execute("edit.defineCustomShape", json!({"name": "Mixed"})).unwrap();
    assert_eq!(stored(&s), 1);
}
