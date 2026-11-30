use serde_json::{Value, json};

use crate::Session;

fn shape_document() -> (Session, u64) {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 160, "height": 120})).unwrap();
    let layer = session.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 80, 80]})).unwrap();
    (session, layer["layer"].as_u64().unwrap())
}

#[test]
fn shape_additions_record_one_history_step_without_inserting_a_layer() {
    let (mut session, layer) = shape_document();
    let state = session.active().unwrap();
    let steps = state.history.past_len();
    let layers = state.doc.layers.len();
    let rect = [30, 30, 40, 40];
    let cases = [
        (json!({"kind": "triangle", "rect": rect, "historyName": "Triangle Tool"}), "combine", "Triangle Tool"),
        (json!({"kind": "triangle", "rect": rect, "historyName": "Triangle Tool"}), "subtract", "Triangle Tool"),
        (json!({"kind": "ellipse", "rect": rect, "historyName": "Ellipse Tool"}), "intersect", "Ellipse Tool"),
        (json!({"kind": "line", "from": [20, 20], "to": [60, 60], "weight": 6, "historyName": "Line Tool"}), "combine", "Line Tool"),
        (json!({"kind": "triangle", "rect": rect}), "combine", "Add Shape"),
        (json!({"kind": "triangle", "rect": rect, "historyName": "Freeform Pen"}), "combine", "Add Shape"),
    ];

    for (mut params, op, label) in cases {
        params["addTo"] = Value::from(layer);
        params["op"] = Value::from(op);
        let result = session.execute("shape.create", params).unwrap();
        let state = session.active().unwrap();
        assert_eq!(result["layer"], layer);
        assert_eq!(result["path"]["subpaths"][1]["op"], op);
        assert_eq!(state.history.undo_label(), Some(label));
        assert_eq!(state.history.past_len(), steps + 1);
        assert_eq!(state.doc.layers.len(), layers);
        assert!(session.undo());
    }
}

#[test]
fn unknown_shape_addition_history_name_leaves_the_document_unchanged() {
    let (mut session, layer) = shape_document();
    let state = session.active().unwrap();
    let before = state.doc.clone();
    let steps = state.history.past_len();
    let params = json!({"kind": "triangle", "rect": [30, 30, 40, 40], "addTo": layer, "historyName": "Unknown Tool"});
    assert!(session.execute("shape.create", params).is_err());
    let state = session.active().unwrap();
    assert_eq!(state.history.past_len(), steps);
    assert_eq!(state.doc, before);
}
