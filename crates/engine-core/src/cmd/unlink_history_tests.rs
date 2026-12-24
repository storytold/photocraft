use serde_json::json;

#[test]
fn link_toggle_history_names_the_operation_for_one_or_both_layers() {
    for (single, explicit) in [(true, false), (false, false), (false, true)] {
        let params = |linked: bool| if explicit { json!({"linked": linked}) } else { json!({}) };
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
        let first = s.execute("layer.new.layer", json!({})).unwrap()["layer"].clone();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("layer.select", json!({"layer": first, "mode": "toggle"})).unwrap();

        let before = s.active().unwrap().history.past_len();
        assert_eq!(s.execute("layer.linkLayers", params(true)).unwrap()["linked"], true);
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Link Layers"));
        if single {
            s.execute("layer.select", json!({"layer": first})).unwrap();
        }
        assert_eq!(s.execute("layer.linkLayers", params(false)).unwrap()["linked"], false);
        let history = &s.active().unwrap().history;
        assert_eq!(history.past_len(), before + 2);
        assert_eq!(history.undo_label(), Some("Unlink Layers"));
    }
}
