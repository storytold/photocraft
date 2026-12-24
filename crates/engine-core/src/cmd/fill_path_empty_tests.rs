//! #29259: `path.fill` refuses a path with nothing to fill instead of adding an empty history step.

use serde_json::{Value, json};

use crate::Session;

fn session(knots: Value, closed: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("path.set", json!({"name": "P", "path": {"subpaths": [{"closed": closed, "knots": knots}]}})).unwrap();
    s
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn alpha(s: &Session, x: i32, y: i32) -> f32 {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)[3]
}

#[test]
fn fill_path_with_nothing_to_fill_is_refused() {
    let cases = [
        // Fully outside the canvas, one of them less than a pixel away (a feather would reach in from there).
        (json!([[500, 50], [600, 50], [600, 150], [500, 150]]), true, vec![0, 5]),
        (json!([[-50, 50], [-0.5, 50], [-0.5, 150], [-50, 150]]), true, vec![0]),
        // Open straight lines.
        (json!([[20, 280], [380, 280]]), false, vec![0, 5]),
        (json!([[20, 20], [380, 280]]), false, vec![0, 5]),
        // Bounds that overlap the canvas while the triangle itself misses it (it lies beyond the line x + y = 0).
        (json!([[-5, 2], [2, -5], [-20, -20]]), true, vec![0]),
        // The same triangle with its slanted edge only touching the canvas corner.
        (json!([[-5, 5], [5, -5], [-20, -20]]), true, vec![0]),
        // A concave L whose convex hull covers the canvas corner while the outline stays 10 px away.
        (json!([[-50, -50], [100, -50], [100, -10], [-10, -10], [-10, 100], [-50, 100]]), true, vec![0]),
    ];
    for (knots, closed, feathers) in cases {
        for feather in feathers {
            let mut s = session(knots.clone(), closed);
            let before = steps(&s);
            let result = s.execute("path.fill", json!({"name": "P", "color": "#c81e1e", "feather": feather}));
            assert!(result.is_err(), "{knots} feather {feather}");
            assert_eq!(steps(&s), before, "{knots} feather {feather}");
        }
    }
}

#[test]
fn fill_path_off_canvas_rectangle_with_straight_subpath_is_refused() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let rect = json!({"closed": true, "knots": [[500, 50], [600, 50], [600, 150], [500, 150]]});
    let line = json!({"closed": false, "knots": [[20, 280], [380, 280]]});
    s.execute("path.set", json!({"name": "P", "path": {"subpaths": [rect, line]}})).unwrap();
    let before = steps(&s);
    assert!(s.execute("path.fill", json!({"name": "P", "color": "#c81e1e"})).is_err());
    assert_eq!(steps(&s), before);
}

#[test]
fn fill_path_with_huge_coordinates_still_fills_what_the_rasterizer_covers() {
    let mut s = session(json!([[-1e18, -1e18], [1e18, 1e18], [20, 30]]), true);
    s.execute("path.fill", json!({"name": "P", "color": "#c81e1e"})).unwrap();
    assert!(alpha(&s, 20, 25) > 0.99);
}

#[test]
fn fill_path_surrounding_the_canvas_fills_it() {
    let mut s = session(json!([[-50, -50], [500, -50], [500, 400], [-50, 400]]), true);
    s.execute("path.fill", json!({"name": "P", "color": "#c81e1e"})).unwrap();
    assert!(alpha(&s, 0, 0) > 0.99 && alpha(&s, 399, 299) > 0.99);
}

#[test]
fn fill_path_tells_a_huge_straight_line_from_a_thin_huge_triangle() {
    let mut s = session(json!([[0, 0], [1e12, 7e11]]), false);
    let before = steps(&s);
    assert!(s.execute("path.fill", json!({"name": "P", "color": "#c81e1e"})).is_err());
    assert_eq!(steps(&s), before);

    // A 0.05 px offset between 1e15 coordinates is real area, and covers part of pixel (25, 25).
    let mut s = session(json!([[-1e15, -1e15], [1e15, 1e15], [20, 20.05]]), true);
    s.execute("path.fill", json!({"name": "P", "color": "#c81e1e"})).unwrap();
    assert!(alpha(&s, 25, 25) > 0.0);
}

#[test]
fn fill_path_reports_the_layer_refusal_before_an_empty_fill() {
    let line = json!([[20, 280], [380, 280]]);
    let off = json!([[500, 50], [600, 50], [600, 150], [500, 150]]);
    for knots in [line, off] {
        let closed = knots.as_array().unwrap().len() > 2;
        let mut s = session(knots, closed);
        s.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
        let before = steps(&s);
        let err = s.execute("path.fill", json!({"name": "P", "color": "#c81e1e"})).unwrap_err().to_string();
        assert!(err.contains("is locked"), "{err}");
        assert_eq!(steps(&s), before);
    }
}

#[test]
fn fill_path_reports_a_missing_pixel_layer_before_an_empty_fill() {
    let mut s = session(json!([[20, 280], [380, 280]]), false);
    s.execute("layer.new.group", json!({})).unwrap();
    let before = steps(&s);
    let err = s.execute("path.fill", json!({"name": "P", "color": "#c81e1e"})).unwrap_err().to_string();
    assert!(err.contains("needs a pixel layer"), "{err}");
    assert_eq!(steps(&s), before);
}

#[test]
fn fill_path_partly_outside_or_at_zero_opacity_is_accepted() {
    let knots = json!([[-50, 50], [50, 50], [50, 150], [-50, 150]]);
    let mut s = session(knots.clone(), true);
    s.execute("path.fill", json!({"name": "P", "color": "#c81e1e"})).unwrap();
    assert!(alpha(&s, 10, 100) > 0.99);

    let mut s = session(knots, true);
    let before = steps(&s);
    s.execute("path.fill", json!({"name": "P", "color": "#c81e1e", "opacity": 0})).unwrap();
    assert_eq!(steps(&s), before + 1);
    assert!(alpha(&s, 10, 100) <= 0.0);
}
