use serde_json::json;

#[test]
fn merge_channels_names_the_result_and_its_initial_state() {
    let mut s = crate::session();
    s.execute("file.new", json!({"name":"Untitled-1", "width":8, "height":8})).unwrap();
    for (params, expected) in [(json!({}), "Untitled-2"), (json!({"name":"Proof"}), "Proof")] {
        for name in ["Red", "Green", "Blue"] {
            s.execute("file.new", json!({"name":name, "width":8, "height":8, "mode":"grayscale", "depth":16, "resolution":150})).unwrap();
        }
        let source = s.active().unwrap().doc.clone();
        s.execute("channel.merge", params).unwrap();
        let result = s.active().unwrap();
        assert_eq!(result.doc.name, expected);
        assert_eq!(result.history.entries(), ["Merge Channels"]);
        assert_eq!(result.history.undo_label(), None);
        assert_eq!((result.doc.depth, result.doc.resolution_dpi), (source.depth, source.resolution_dpi));
    }
}
