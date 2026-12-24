use serde_json::json;

#[test]
fn showing_one_layer_alone_records_one_optional_visibility_step() {
    for record in [true, false] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("history.options", json!({"makeLayerVisibilityChangesUndoable": record})).unwrap();
        let before = s.active().unwrap().history.past_len();
        let visibility = |s: &crate::Session| s.active().unwrap().doc.layers.iter().map(|l| l.visible).collect::<Vec<_>>();

        s.execute("layer.showOnly", json!({})).unwrap();
        assert_eq!(visibility(&s), [false, true]);
        let history = &s.active().unwrap().history;
        assert_eq!(history.past_len(), before + usize::from(record));
        if record {
            assert_eq!(history.undo_label(), Some("Layer Visibility"));
            s.undo();
            assert_eq!(visibility(&s), [true, true]);
            s.redo();
            assert_eq!(visibility(&s), [false, true]);
        }

        s.execute("layer.showOnly", json!({})).unwrap();
        assert_eq!(visibility(&s), [true, true]);
        assert_eq!(s.active().unwrap().history.past_len(), before + 2 * usize::from(record));
    }
}
