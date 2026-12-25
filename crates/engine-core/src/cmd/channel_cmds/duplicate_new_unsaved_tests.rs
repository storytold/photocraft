use serde_json::json;

#[test]
fn duplicate_to_a_new_document_starts_unsaved_and_asks_on_close() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    // A saved source: only the copy has something to lose.
    let st = s.active_mut().unwrap();
    st.saved_revision = st.revision;
    let history = s.documents()[0].history.entries();

    s.execute("channel.duplicate", json!({"channel": "Alpha 1", "document": "new"})).unwrap();
    assert_eq!(s.active_index(), Some(1));
    assert!(s.active().unwrap().is_dirty(), "the copy was never saved");
    assert_eq!(s.active().unwrap().history.entries(), ["Duplicate Channel"]);
    assert!(!s.documents()[0].is_dirty(), "the source is untouched");
    assert_eq!(s.documents()[0].history.entries(), history);

    let err = s.execute("file.close", json!({"save": "ask"})).unwrap_err();
    assert!(err.to_string().contains("unsaved changes"), "{err}");
    assert_eq!(s.documents().len(), 2, "refusing keeps it open");

    // What the app records once it has written the file.
    s.active_mut().unwrap().saved_to("copy.psd".to_string());
    assert!(!s.active().unwrap().is_dirty(), "saving clears the mark");
    s.execute("file.close", json!({"save": "ask"})).unwrap();
    assert_eq!(s.documents().len(), 1);
}

/// #32096: the split closes the original, so its documents are all that is left of the picture.
#[test]
fn split_channels_documents_start_unsaved_and_ask_on_close() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.split", json!({})).unwrap();
    assert_eq!(s.documents().len(), 4, "red, green, blue and the alpha channel; the original is closed");
    for i in 0..4 {
        assert!(s.documents()[i].is_dirty(), "{} was never saved", s.documents()[i].doc.name);
        let err = s.execute("file.close", json!({"document": i, "save": "ask"})).unwrap_err();
        assert!(err.to_string().contains("unsaved changes"), "{err}");
    }

    s.active_mut().unwrap().saved_to("alpha.psd".to_string());
    s.execute("file.close", json!({"save": "ask"})).unwrap();
    assert_eq!(s.documents().len(), 3, "a saved one closes without a question");
}
