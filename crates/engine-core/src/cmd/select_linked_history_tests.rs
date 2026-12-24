use serde_json::json;

#[test]
fn undo_and_redo_restore_the_selection_and_active_layer_without_dirtying_the_file() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let mut add = || {
        s.execute("layer.new.layer", json!({})).unwrap();
        s.active().unwrap().active_layer.unwrap()
    };
    let (a, b, other) = (add(), add(), add());
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    s.execute("layer.select", json!({"layer": b.0, "mode": "add"})).unwrap();
    s.execute("layer.linkLayers", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    s.execute("layer.select", json!({"layer": other.0, "mode": "add"})).unwrap();
    let st = s.active_mut().unwrap();
    st.saved_revision = st.revision;

    s.execute("layer.selectLinkedLayers", json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Select Linked Layers"));
    assert!(s.undo());
    let st = s.active().unwrap();
    assert_eq!(st.selected_layers(), [a, other]);
    assert_eq!(st.active_layer, Some(other));
    assert!(!st.is_dirty());
    assert!(s.redo());
    let st = s.active().unwrap();
    assert_eq!(st.selected_layers(), [a, b]);
    assert_eq!(st.active_layer, Some(b));
    assert!(!st.is_dirty());
}
