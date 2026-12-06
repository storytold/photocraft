//! #13288: `path.transform` with `subpaths` transforms only the components that start at those subpath indices, as one
//! History step "Transform Path". Without `subpaths` the whole path transforms; a stale or malformed list refuses and
//! changes nothing.

use serde_json::{Value, json};

use crate::Session;

/// A saved path "Path 1": the square A (100,300 to 300,500) and the triangle B.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    let path = json!({"subpaths": [
        {"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]},
        {"closed": true, "knots": [[400, 300], [600, 300], [500, 500]]}
    ]});
    s.execute("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    s
}

/// The anchors of every subpath of "Path 1".
fn anchors(s: &Session) -> Vec<Vec<[f64; 2]>> {
    let p = &s.active().unwrap().doc.paths.iter().find(|p| p.name == "Path 1").unwrap().path;
    p.subpaths.iter().map(|sp| sp.knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect()).collect()
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn transform(s: &mut Session, extra: Value) -> crate::Result<Value> {
    let mut p = json!({"name": "Path 1", "scaleX": 0.5, "scaleY": 0.5});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("path.transform", p)
}

#[test]
fn only_the_named_component_is_transformed_about_its_own_centre() {
    let mut s = session();
    let (before, n) = (anchors(&s), steps(&s));
    transform(&mut s, json!({"subpaths": [0]})).unwrap();
    let after = anchors(&s);
    let want = [[150.0, 350.0], [250.0, 350.0], [250.0, 450.0], [150.0, 450.0]];
    assert!(after[0].iter().zip(want).all(|(a, b)| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6), "{:?}", after[0]);
    assert_eq!(after[1], before[1], "the other component stays");
    assert_eq!(steps(&s), n + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Transform Path"));
}

#[test]
fn without_subpaths_the_whole_path_transforms() {
    let mut s = session();
    let before = anchors(&s);
    transform(&mut s, json!({})).unwrap();
    let after = anchors(&s);
    assert_ne!(after[0], before[0]);
    assert_ne!(after[1], before[1]);
}

#[test]
fn a_list_that_names_no_component_refuses_and_changes_nothing() {
    for bad in [json!([]), json!([1, 7]), json!(["x"]), json!(3)] {
        let mut s = session();
        let (before, n) = (anchors(&s), steps(&s));
        assert!(transform(&mut s, json!({"subpaths": bad})).is_err(), "{bad}");
        assert_eq!((anchors(&s), steps(&s)), (before, n), "{bad}");
    }
    let mut s = session();
    assert!(transform(&mut s, json!({"subpaths": [0], "anchors": [[0, 0]]})).is_err(), "both selectors at once");
}
