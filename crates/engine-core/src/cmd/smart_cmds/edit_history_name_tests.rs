use serde_json::json;

#[test]
fn edit_history_names_the_targeted_filter_across_undo_and_redo() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    s.execute("filter.convertForSmartFilters", json!({})).unwrap();
    s.execute("filter.distort.pinch", json!({"amount": -30})).unwrap();
    s.execute("image.adjustments.vibrance", json!({"vibrance": 35})).unwrap();
    for (edit, label) in [
        (json!({"index":0,"params":{"amount":60}}), "Edit Filter Effect ( Pinch )"),
        (json!({"params":{"vibrance":5}}), "Edit Filter Effect ( Color and vibrance )"),
    ] {
        let before = s.active().unwrap().history.past_len();
        s.execute("layer.smartFilter.setParams", edit).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.history.past_len(), before + 1);
        assert_eq!(st.history.undo_label(), Some(label));
        assert!(s.undo());
        assert_eq!(s.active().unwrap().history.redo_label(), Some(label));
        assert!(s.redo());
        assert_eq!(s.active().unwrap().history.undo_label(), Some(label));
    }
}
