use serde_json::json;

#[test]
fn deleting_layers_together_uses_the_single_layer_history_name() {
    for second in ["layer.new.layer", "layer.new.group"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
        let first = s.execute("layer.new.layer", json!({})).unwrap()["layer"].clone();
        s.execute(second, json!({})).unwrap();
        s.execute("layer.select", json!({"layer": first, "mode": "toggle"})).unwrap();
        let past = s.active().unwrap().history.past_len();

        s.execute("layer.delete", json!({})).unwrap();

        let st = s.active().unwrap();
        assert_eq!(st.doc.layers.len(), 1, "only the background remains");
        assert_eq!(st.history.past_len(), past + 1);
        assert_eq!(st.history.undo_label(), Some("Delete Layer"));
    }
}
