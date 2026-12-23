//! #13289: `path.fill` and `path.stroke` take `subpaths`, the indices of the subpaths to fill or stroke (Path
//! Selection's Fill Subpath… and Stroke Subpath…); the other subpaths are left alone. Without the key the whole path is
//! used, as before. A bad list is an error and changes nothing.

use serde_json::{Value, json};

use super::*;

/// A 200 × 100 document with a new pixel layer and a saved path "Path 1" of two squares: A at (10, 10)–(60, 60) and B at
/// (110, 10)–(160, 60).
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let square = |x: f64| json!({"closed": true, "knots": [[x, 10.0], [x + 50.0, 10.0], [x + 50.0, 60.0], [x, 60.0]]});
    s.execute("path.set", json!({"name": "Path 1", "path": {"subpaths": [square(10.0), square(110.0)]}})).unwrap();
    s
}

/// The alpha of the active layer at (x, y).
fn alpha(s: &Session, x: i32, y: i32) -> f32 {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)[3]
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn fill_with_subpaths_fills_only_the_listed_subpaths() {
    let mut s = session();
    s.execute("path.fill", json!({"name": "Path 1", "subpaths": [1], "color": "#ff0000"})).unwrap();
    assert_eq!(alpha(&s, 35, 35), 0.0, "square A is not filled");
    assert!(alpha(&s, 135, 35) > 0.99, "square B is filled");
}

#[test]
fn fill_without_subpaths_fills_the_whole_path_as_before() {
    let mut s = session();
    s.execute("path.fill", json!({"name": "Path 1", "color": "#ff0000"})).unwrap();
    assert!(alpha(&s, 35, 35) > 0.99 && alpha(&s, 135, 35) > 0.99);
}

#[test]
fn stroke_with_subpaths_strokes_only_the_listed_subpaths() {
    let mut s = session();
    s.execute("path.stroke", json!({"name": "Path 1", "subpaths": [0], "tool": "pencil", "size": 4, "color": "#0000ff", "opacity": 100})).unwrap();
    assert!(alpha(&s, 10, 35) > 0.9, "square A's left edge is stroked");
    assert_eq!(alpha(&s, 110, 35), 0.0, "square B's left edge is not");
}

#[test]
fn a_bad_subpath_list_is_an_error_and_changes_nothing() {
    let mut s = session();
    let before = steps(&s);
    let bad: [Value; 7] = [json!([]), json!([2]), json!([-1]), json!([0.5]), json!(["0"]), json!(3), json!([u64::MAX])];
    for list in bad {
        for cmd in ["path.fill", "path.stroke"] {
            let err = s.execute(cmd, json!({"name": "Path 1", "subpaths": list.clone()}));
            assert!(err.is_err(), "{cmd} with subpaths {list} is refused");
        }
    }
    assert_eq!(steps(&s), before, "no History step");
    assert_eq!(alpha(&s, 35, 35), 0.0);
    assert_eq!(alpha(&s, 135, 35), 0.0);
}

/// Filling one subpath of an inverted path fills that subpath, not the complement of it: the whole path's inversion
/// does not carry over to an explicit subset (review of #22584).
#[test]
fn fill_with_subpaths_of_an_inverted_path_fills_only_the_listed_subpaths() {
    let mut s = session();
    let square = |x: f64| json!({"closed": true, "knots": [[x, 10.0], [x + 50.0, 10.0], [x + 50.0, 60.0], [x, 60.0]]});
    s.execute("path.set", json!({"name": "Path 1", "path": {"subpaths": [square(10.0), square(110.0)], "inverted": true}})).unwrap();
    s.execute("path.fill", json!({"name": "Path 1", "subpaths": [1], "color": "#ff0000"})).unwrap();
    assert!(alpha(&s, 135, 35) > 0.99, "square B is filled");
    assert_eq!(alpha(&s, 35, 35), 0.0, "square A is not filled");
    assert_eq!(alpha(&s, 90, 85), 0.0, "the canvas outside both squares is not filled");
}
