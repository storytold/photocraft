//! #31383: `shape.edit` limits a corner radius to what fits the shape, and stores and returns the limited one.

use photocraft_doc::{Knot, LayerContent, LiveShape, ShapeLayer};
use serde_json::{Value, json};

use crate::Session;

/// A document with the shape `params` makes as its active layer.
fn session(params: Value) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("shape.create", params).unwrap();
    s
}

fn shape(s: &Session) -> ShapeLayer {
    let st = s.active().unwrap();
    let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a shape layer") };
    shape.clone()
}

fn corner_radius(s: &Session) -> f64 {
    match shape(s).live {
        Some(LiveShape::Triangle { corner_radius, .. } | LiveShape::Polygon { corner_radius, .. }) => corner_radius,
        other => panic!("{other:?}"),
    }
}

/// The outline as if the radius were stored as it was typed.
fn outline(s: &Session, typed: f64) -> Vec<Knot> {
    let mut live = shape(s).live.unwrap();
    if let LiveShape::Triangle { corner_radius, .. } | LiveShape::Polygon { corner_radius, .. } = &mut live {
        *corner_radius = typed;
    }
    photocraft_vector::shapes::live_path(&live).subpaths.remove(0).knots
}

#[test]
fn the_radii_of_a_rectangle_shrink_together() {
    let mut s = session(json!({"kind": "roundedRect", "rect": [50, 50, 200, 120], "radii": [1, 2, 3, 1]}));
    let info = s.execute("shape.edit", json!({"radii": [500, 2, 3, 1]})).unwrap();
    let Some(LiveShape::Rect { radii, .. }) = shape(&s).live else { panic!("a rectangle") };
    for (got, want) in radii.iter().zip([119.76, 0.48, 0.72, 0.24]) {
        assert!((got - want).abs() < 0.005, "{radii:?}");
    }
    assert!(info.to_string().contains("119.76"), "the reply holds them: {info}");
    // A smaller shape keeps the radii it has, as before.
    s.execute("shape.edit", json!({"rect": [50, 50, 60, 40]})).unwrap();
    assert!(matches!(shape(&s).live, Some(LiveShape::Rect { radii: kept, .. }) if kept == radii));
}

/// Squeezed, the corners are no longer round, and here the radius it keeps doesn't fit. The same radius again changes neither.
#[test]
fn the_radius_a_shape_has_leaves_its_outline_alone() {
    let mut s = session(json!({"kind": "roundedRect", "rect": [50, 50, 160, 80], "radius": 40}));
    s.execute("shape.edit", json!({"rect": [50, 50, 160, 60]})).unwrap();
    s.execute("edit.transform", json!({"scaleX": 100, "scaleY": 50})).unwrap();
    let squeezed = shape(&s);
    let Some(LiveShape::Rect { rect, radii }) = squeezed.live else { panic!("a rectangle") };
    assert!(radii[0] > rect[3] / 2.0, "{radii:?} in {rect:?}");
    s.execute("shape.edit", json!({"radii": radii})).unwrap();
    assert_eq!(shape(&s), squeezed);
    // Sent along with a new size it stays as well, and a new one draws round corners again.
    s.execute("shape.edit", json!({"rect": [50, 50, 160, 20], "radii": radii})).unwrap();
    assert!(matches!(shape(&s).live, Some(LiveShape::Rect { radii: kept, .. }) if kept == radii));
    s.execute("shape.edit", json!({"radii": [500, 500, 500, 500]})).unwrap();
    let round = shape(&s);
    assert_eq!(round.path, photocraft_vector::shapes::live_path(round.live.as_ref().unwrap()));
}

#[test]
fn a_triangle_a_polygon_and_a_star_take_the_largest_radius_that_fits() {
    let shapes = [
        (json!({"kind": "triangle", "rect": [50, 50, 120, 100]}), 33.36, 2.0),
        (json!({"kind": "polygon", "sides": 6, "rect": [50, 50, 100, 100]}), 43.3, 0.1),
        (json!({"kind": "star", "sides": 5, "starRatio": 0.5, "rect": [50, 50, 100, 100]}), 6.66, 2.5),
    ];
    for (params, about, within) in shapes {
        let mut s = session(params.clone());
        s.execute("shape.edit", json!({"cornerRadius": 500})).unwrap();
        let largest = corner_radius(&s);
        assert!((largest - about).abs() < within, "{params}: {largest}, about {about}");
        assert_eq!(shape(&s).path.subpaths[0].knots, outline(&s, 500.0), "{params}: drawn as the typed radius is");
        assert_ne!(outline(&s, largest * 0.9), outline(&s, 500.0), "{params}: and no smaller one is");
        s.execute("shape.edit", json!({"cornerRadius": 4})).unwrap();
        assert_eq!(corner_radius(&s), 4.0, "{params}: a radius that fits stays");
    }
}
