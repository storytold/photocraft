//! #30852: New Guides From Shape takes each visible shape, in one history step.

use crate::Session;
use photocraft_doc::LayerId;
use serde_json::json;

const GUIDES: &str = "view.newGuidesFromShape";

fn pair() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    s.execute("shape.create", json!({"kind": "ellipse", "rect": [100, 100, 200, 160]})).unwrap();
    let first = s.active().unwrap().active_layer.unwrap();
    s.execute("shape.create", json!({"kind": "rect", "rect": [400, 300, 300, 200]})).unwrap();
    let second = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.select", json!({"layers": [first.0, second.0]})).unwrap();
    (s, first, second)
}

#[test]
fn a_selection_and_a_group_each_add_the_edges_of_both_shapes_in_one_step() {
    for group in [false, true] {
        let (mut s, _, _) = pair();
        if group {
            s.execute("layer.groupLayers", json!({})).unwrap();
        }
        let before = s.active().unwrap().history.past_len();
        assert!(s.is_enabled(GUIDES), "group {group}");
        s.execute(GUIDES, json!({})).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.doc.guides.vertical, [100.0, 300.0, 400.0, 700.0], "group {group}");
        assert_eq!(st.doc.guides.horizontal, [100.0, 260.0, 300.0, 500.0], "group {group}");
        assert_eq!(st.history.past_len(), before + 1);
        assert!(s.undo());
        let guides = &s.active().unwrap().doc.guides;
        assert!(guides.vertical.is_empty() && guides.horizontal.is_empty());
    }
}

#[test]
fn a_named_shape_takes_precedence_and_its_guides_are_not_added_twice() {
    let (mut s, first, _) = pair();
    let result = s.execute(GUIDES, json!({"layer": first.0})).unwrap();
    assert_eq!(result["bounds"], json!([100.0, 100.0, 300.0, 260.0]));
    assert_eq!(s.active().unwrap().doc.guides.vertical, [100.0, 300.0]);
    s.execute(GUIDES, json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.guides.vertical, [100.0, 300.0, 400.0, 700.0]);
}

#[test]
fn a_hidden_shape_contributes_no_edges_and_cannot_be_targeted_alone() {
    let (mut s, first, second) = pair();
    s.execute("layer.setProps", json!({"layer": first.0, "visible": false})).unwrap();
    s.execute("layer.select", json!({"layers": [first.0, second.0]})).unwrap();
    let hidden = json!({"layer": first.0});
    assert!(!s.is_enabled_with(GUIDES, &hidden));
    assert!(s.execute(GUIDES, hidden).is_err());
    s.execute("layer.groupLayers", json!({})).unwrap();
    s.execute(GUIDES, json!({})).unwrap();
    let guides = &s.active().unwrap().doc.guides;
    assert_eq!(guides.vertical, [400.0, 700.0]);
    assert_eq!(guides.horizontal, [300.0, 500.0]);
}
