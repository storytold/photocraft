//! Filter > Render > Tree names its History step "Tree", without the menu entry's ellipsis (#32290).

use serde_json::json;

#[test]
fn tree_names_one_history_step_and_the_optional_new_layer() {
    for new_layer in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 80, "height": 60})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let before = s.active().unwrap().history.past_len();

        s.execute("filter.render.tree", json!({"newLayer": new_layer, "baseTreeType": 1})).unwrap();
        let d = s.active().unwrap();
        assert_eq!(d.history.past_len(), before + 1);
        assert_eq!(d.history.undo_label(), Some("Tree"));
        if new_layer {
            assert_eq!(d.doc.layer(d.active_layer.unwrap()).unwrap().name, "Tree");
        }

        s.undo();
        assert_eq!(s.active().unwrap().history.redo_label(), Some("Tree"));
        s.redo();
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Tree"));
    }
}
