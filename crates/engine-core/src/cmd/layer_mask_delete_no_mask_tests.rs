use serde_json::json;

const DELETE: &str = "layer.layerMask.delete";

#[test]
fn a_vector_mask_alone_does_not_enable_deleting_a_pixel_mask() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.vectorMask.revealAll", json!({})).unwrap();
    let d = s.active().unwrap();
    let (before, steps) = (d.doc.clone(), d.history.past_len());
    assert!(!s.is_enabled(DELETE));
    assert!(s.execute(DELETE, json!({})).is_err());
    let d = s.active().unwrap();
    assert_eq!(d.doc, before);
    assert_eq!(d.history.past_len(), steps);
}

#[test]
fn delete_accepts_disabled_masks_on_groups_and_shapes() {
    for (command, params) in [("layer.new.group", json!({})), ("shape.create", json!({"kind": "rect", "rect": [2, 2, 10, 10], "fill": "#ff0000"}))] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 24, "height": 24})).unwrap();
        s.execute(command, params).unwrap();
        assert!(!s.is_enabled(DELETE), "{command}");
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        assert!(s.is_enabled(DELETE));
        s.execute("layer.layerMask.enabled", json!({"enabled": false})).unwrap();
        s.execute(DELETE, json!({})).unwrap();
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Delete Layer Mask"));
        assert!(!s.is_enabled(DELETE));
    }
}
