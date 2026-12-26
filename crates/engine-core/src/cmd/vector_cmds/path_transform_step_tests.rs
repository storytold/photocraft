//! What `path.transform` does to the state around the path: the painting symmetry and a floating selection.

use serde_json::json;

use crate::Session;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    s
}

#[test]
fn the_symmetry_taken_from_a_path_turns_with_it() {
    for name in ["work", "Axis"] {
        let mut s = session();
        s.execute("path.set", json!({"name": name, "path": {"subpaths": [{"knots": [[30, 10], [30, 90]]}]}})).unwrap();
        s.execute("paint.symmetryFromPath", json!({"name": name})).unwrap();
        let before = s.active().unwrap().symmetry.clone();
        s.execute("path.transform", json!({"name": name, "angle": 90, "stepName": "Rotate"})).unwrap();
        let turned = s.active().unwrap().symmetry.clone();
        assert_ne!(turned, before, "{name}");
        // The axis is the one the turned path gives.
        s.execute("paint.symmetryFromPath", json!({"name": name})).unwrap();
        assert_eq!(s.active().unwrap().symmetry, turned, "{name}");
        while s.active().unwrap().history.undo_label() != Some("Rotate") {
            assert!(s.undo());
        }
        assert!(s.undo());
        assert_eq!(s.active().unwrap().symmetry, before, "{name}: Undo puts the axis back");
    }
}

#[test]
fn a_refused_step_name_leaves_a_floating_selection_floating() {
    let mut s = session();
    s.execute("path.set", json!({"path": {"subpaths": [{"knots": [[30, 10], [30, 90]]}]}})).unwrap();
    // The Background takes no float; an ordinary layer does.
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    s.execute("select.float", json!({"dx": 5})).unwrap();
    assert!(s.active().unwrap().floating.is_some(), "setup floats");
    let past = s.active().unwrap().history.past_len();
    assert!(s.execute("path.transform", json!({"angle": 90, "stepName": "Turn"})).is_err());
    let st = s.active().unwrap();
    assert!(st.floating.is_some(), "the piece still floats");
    assert_eq!(st.history.past_len(), past);
}
