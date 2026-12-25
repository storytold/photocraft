use serde_json::json;

#[test]
fn select_and_mask_numbers_each_result_and_labels_only_its_history() {
    let mut s = crate::session();
    s.execute("file.new", json!({"name":"Untitled-1", "width":16, "height":12, "background":"white"})).unwrap();
    s.execute("select.rect", json!({"x":2, "y":1, "width":8, "height":6})).unwrap();
    let source = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.entries();

    for (output, expected) in [("newDocument", "Untitled-2"), ("newDocumentWithMask", "Untitled-3")] {
        s.set_active(0);
        s.execute("select.refineEdge", json!({"output":output})).unwrap();
        let result = s.active().unwrap();
        assert_eq!(result.doc.name, expected);
        assert_eq!(result.history.entries(), ["Select and Mask"]);
        assert_eq!(result.doc.layers[0].mask.is_some(), output == "newDocumentWithMask");
        assert!(std::sync::Arc::ptr_eq(&s.documents()[0].doc, &source));
        assert_eq!(s.documents()[0].history.entries(), history);
    }
}
