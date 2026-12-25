use serde_json::json;

#[test]
fn vector_mask_menu_history_follows_the_resulting_state() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    s.execute("layer.vectorMask.revealAll", json!({})).unwrap();
    for (command, key, off, on) in [
        ("layer.vectorMask.enabled", "enabled", "Disable Vector Mask", "Enable Vector Mask"),
        ("layer.vectorMask.linked", "linked", "Unlink Vector Mask", "Link Vector Mask"),
    ] {
        for (state, label) in [(false, off), (true, on)] {
            let past = s.active().unwrap().history.past_len();
            assert_eq!(s.execute(command, json!({})).unwrap()[key], state);
            let history = &s.active().unwrap().history;
            assert_eq!(history.past_len(), past + 1);
            assert_eq!(history.undo_label(), Some(label));
        }
    }
}
