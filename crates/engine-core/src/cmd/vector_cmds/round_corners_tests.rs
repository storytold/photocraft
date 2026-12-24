//! Layer › Round Corners… (#9820): `shape.roundCorners` rounds every corner anchor of shape layers drawn as paths,
//! in one History step, and leaves live shapes, which keep their own corner radius, alone.

use serde_json::{Value, json};

use crate::Session;
use photocraft_doc::{LayerContent, LayerId, ShapeLayer};

const CMD: &str = "shape.roundCorners";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    s
}

/// A shape layer drawn as a path (as the Pen draws one): returns its id.
fn path_shape(s: &mut Session, subpaths: Value) -> u64 {
    s.execute("shape.create", json!({"kind": "path", "path": {"subpaths": subpaths}, "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap()
}

/// A sharp square from (10, 10) to (90, 90).
fn square(s: &mut Session) -> u64 {
    path_shape(s, json!([{"closed": true, "knots": [[10, 10], [90, 10], [90, 90], [10, 90]]}]))
}

fn shape(s: &Session, id: u64) -> ShapeLayer {
    match &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Shape(sh) => sh.clone(),
        other => panic!("not a shape: {}", other.kind_name()),
    }
}

fn alpha(s: &Session, id: u64, x: i32, y: i32) -> f32 {
    shape(s, id).cache.unwrap().rgba(x, y)[3]
}

fn past(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn a_pen_square_loses_its_corner_pixels_in_one_undoable_step() {
    let mut s = session();
    let id = square(&mut s);
    let before = shape(&s, id).path;
    assert!(alpha(&s, id, 11, 11) > 0.99, "the sharp corner is filled");
    let steps = past(&s);
    let out = s.execute(CMD, json!({"radius": 20})).unwrap();
    assert_eq!(out["corners"], 4);
    assert_eq!(past(&s), steps + 1, "one History step");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Round Corners"));
    let rounded = shape(&s, id);
    assert_eq!(rounded.path.subpaths[0].knots.len(), 8, "each corner became an arc");
    assert!(rounded.live.is_none());
    // The corner is cut away; the middle of the shape and of each side stay filled.
    for (x, y) in [(11, 11), (88, 11), (88, 88), (11, 88)] {
        assert_eq!(alpha(&s, id, x, y), 0.0, "({x},{y}) is outside the rounded corner");
    }
    for (x, y) in [(50, 50), (50, 11), (11, 50), (88, 50), (50, 88)] {
        assert!(alpha(&s, id, x, y) > 0.99, "({x},{y}) stays filled");
    }
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(shape(&s, id).path, before);
    assert!(alpha(&s, id, 11, 11) > 0.99, "undo brings the corner back");
}

#[test]
fn a_curved_pen_path_is_rounded_where_its_curves_meet() {
    let mut s = session();
    // A lens: two curves meeting at sharp corners at (10, 50) and (90, 50).
    let id = path_shape(
        &mut s,
        json!([{"closed": true, "knots": [
            {"anchor": [10, 50], "in": [34, 82], "out": [34, 18]},
            {"anchor": [90, 50], "in": [66, 18], "out": [66, 82]}
        ]}]),
    );
    assert!(alpha(&s, id, 12, 50) > 0.5, "the sharp tip is filled");
    s.execute(CMD, json!({"radius": 8})).unwrap();
    let sh = shape(&s, id);
    let knots = &sh.path.subpaths[0].knots;
    assert_eq!(knots.len(), 4);
    // The segments between the arcs are still curves.
    assert!(knots.iter().any(|k| k.out_ctrl != k.anchor && (k.out_ctrl.y - k.anchor.y).abs() > 5.0));
    assert_eq!(alpha(&s, id, 10, 50), 0.0, "the tip is rounded off");
    assert!(alpha(&s, id, 50, 50) > 0.99);
}

#[test]
fn every_selected_path_shape_is_rounded_and_a_live_shape_is_left_alone() {
    let mut s = session();
    let a = square(&mut s);
    let b = path_shape(&mut s, json!([{"closed": true, "knots": [[20, 20], [60, 20], [40, 60]]}]));
    let live = s.execute("shape.create", json!({"kind": "rect", "rect": [5, 5, 30, 30]})).unwrap()["layer"].as_u64().unwrap();
    let live_before = shape(&s, live);
    s.execute("layer.select", json!({"layer": a})).unwrap();
    for id in [b, live] {
        s.execute("layer.select", json!({"layer": id, "mode": "add"})).unwrap();
    }
    let steps = past(&s);
    let out = s.execute(CMD, json!({"radius": 5})).unwrap();
    assert_eq!(past(&s), steps + 1, "one History step for every layer");
    assert_eq!(out["layers"].as_array().map(Vec::len), Some(2));
    assert_eq!(shape(&s, a).path.subpaths[0].knots.len(), 8);
    assert_eq!(shape(&s, b).path.subpaths[0].knots.len(), 6);
    assert_eq!(shape(&s, live).path, live_before.path);
    assert_eq!(shape(&s, live).live, live_before.live);
}

#[test]
fn a_live_shape_is_refused_and_the_command_is_unavailable() {
    let mut s = session();
    let live = s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 50, 50]})).unwrap()["layer"].as_u64().unwrap();
    let spec = crate::commands::find(CMD).unwrap();
    assert!((spec.enabled)(&s).is_err(), "unavailable with only a live shape selected");
    let steps = past(&s);
    assert!(s.execute(CMD, json!({"radius": 10})).is_err());
    assert!(s.execute(CMD, json!({"radius": 10, "layer": live})).is_err());
    assert_eq!(past(&s), steps, "no History step");
    let id = square(&mut s);
    assert!((spec.enabled)(&s).is_ok(), "available on a path shape");
    s.execute(CMD, json!({"radius": 10, "layer": id})).unwrap();
}

#[test]
fn bad_radii_and_paths_without_corners_change_nothing() {
    let mut s = session();
    let id = square(&mut s);
    let before = shape(&s, id).path;
    let steps = past(&s);
    for p in [json!({}), json!({"radius": 0}), json!({"radius": -5}), json!({"radius": 1e9}), json!({"radius": "big"})] {
        assert!(s.execute(CMD, p.clone()).is_err(), "{p}");
    }
    // Smooth anchors only: nothing to round, and the command says so instead of reporting a change.
    let smooth = path_shape(
        &mut s,
        json!([{"closed": true, "knots": [
            {"anchor": [50, 10], "in": [30, 10], "out": [70, 10], "smooth": true},
            {"anchor": [90, 50], "in": [90, 30], "out": [90, 70], "smooth": true},
            {"anchor": [50, 90], "in": [70, 90], "out": [30, 90], "smooth": true},
            {"anchor": [10, 50], "in": [10, 70], "out": [10, 30], "smooth": true}
        ]}]),
    );
    let steps_after_create = past(&s);
    assert!(s.execute(CMD, json!({"radius": 10, "layer": smooth})).is_err());
    assert_eq!(past(&s), steps_after_create);
    assert_eq!(shape(&s, id).path, before);
    assert!(steps < steps_after_create);
}
