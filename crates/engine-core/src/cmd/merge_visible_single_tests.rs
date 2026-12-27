use serde_json::json;

#[test]
fn one_visible_adjustment_stays_editable_and_hidden_layers_survive() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s.execute("layer.setProps", json!({"visible":false})).unwrap();
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let st = s.active().unwrap();
    let (doc, target, steps) = (st.doc.clone(), st.active_layer, st.history.past_len());
    s.execute("layer.mergeVisible", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), steps + 1);
    assert_eq!(st.history.undo_label(), Some("Merge Visible"));
    assert_eq!(st.doc.layers, doc.layers);
    assert_eq!(st.active_layer, target);

    s.execute("layer.setProps", json!({"visible":false})).unwrap();
    let before = s.active().unwrap().history.past_len();
    assert!(s.execute("layer.mergeVisible", json!({})).is_err());
    assert_eq!(s.active().unwrap().history.past_len(), before);
}
