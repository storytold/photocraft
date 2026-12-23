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
