use serde_json::json;

#[test]
fn flame_names_one_history_step_and_the_optional_new_layer() {
    for new_layer in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 80, "height": 60})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let before = s.active().unwrap().history.past_len();

        s.execute("filter.render.flame", json!({"newLayer": new_layer})).unwrap();
        let d = s.active().unwrap();
        assert_eq!(d.history.past_len(), before + 1);
        assert_eq!(d.history.undo_label(), Some("Flame"));
        if new_layer {
            assert_eq!(d.doc.layer(d.active_layer.unwrap()).unwrap().name, "Flame");
        }

        s.undo();
        assert_eq!(s.active().unwrap().history.redo_label(), Some("Flame"));
        s.redo();
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Flame"));
    }
}
