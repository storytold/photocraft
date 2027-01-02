//! #30849, #30850: New Guides From Shape puts guides at the edges of the shape's curve, and nowhere else.

use serde_json::{Value, json};

use crate::Session;

/// A document with the shape `kind` in `rect`, turned by `degrees` about its centre.
fn session(kind: &str, rect: [f64; 4], degrees: f64) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 700})).unwrap();
    s.execute("shape.create", json!({"kind": kind, "rect": rect})).unwrap();
    if degrees != 0.0 {
        let (x, y) = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
        let (sin, cos) = degrees.to_radians().sin_cos();
        s.execute("shape.edit", json!({"transform": [cos, sin, -sin, cos, x - cos * x + sin * y, y - sin * x - cos * y]})).unwrap();
    }
    s
}

/// The vertical and the horizontal guides after the command, which adds one step.
fn guides(s: &mut Session) -> [Vec<f64>; 2] {
    let past = s.active().unwrap().history.past_len();
    s.execute("view.newGuidesFromShape", Value::Null).unwrap();
    let st = s.active().unwrap();
    assert_eq!((st.history.past_len(), st.history.undo_label()), (past + 1, Some("New Guides From Shape")));
    [st.doc.guides.vertical.clone(), st.doc.guides.horizontal.clone()]
}

#[track_caller]
fn assert_near(got: &[Vec<f64>; 2], want: [[f64; 2]; 2]) {
    let near = got.iter().zip(want).all(|(got, want)| got.len() == 2 && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.1));
    assert!(near, "{got:?}, not {want:?}");
}

#[test]
fn a_shape_gets_guides_at_its_four_edges_only() {
    assert_near(&guides(&mut session("ellipse", [150.0, 450.0, 200.0, 200.0], 0.0)), [[150.0, 350.0], [450.0, 650.0]]);
    assert_near(&guides(&mut session("rect", [400.0, 300.0, 300.0, 200.0], 30.0)), [[370.09, 729.91], [238.41, 561.59]]);
}

/// The handles of the turned ellipse reach past its curve.
#[test]
fn a_turned_ellipse_gets_guides_at_the_curve() {
    assert_near(&guides(&mut session("ellipse", [150.0, 450.0, 200.0, 100.0], 30.0)), [[159.86, 340.14], [433.86, 566.14]]);
}

#[test]
fn a_position_with_a_guide_is_skipped_and_the_step_still_comes() {
    let mut s = session("ellipse", [150.0, 450.0, 200.0, 200.0], 0.0);
    let first = guides(&mut s);
    assert_eq!(guides(&mut s), first);
}
