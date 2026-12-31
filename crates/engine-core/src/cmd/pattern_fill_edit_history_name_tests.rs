use super::*;

#[test]
fn editing_a_pattern_has_its_own_history_name_through_undo_and_redo() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    s.execute(CREATE, json!({"pattern": "Checkerboard"})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.history.undo_label(), Some("New Pattern Fill Layer"));
    let original = st.doc.clone();
    let steps = st.history.past_len();

    s.execute(SET, json!({"scale": 175})).unwrap();
    let st = s.active().unwrap();
    let changed = st.doc.clone();
    assert_ne!(*changed, *original);
    assert_eq!(st.history.past_len(), steps + 1);
    assert_eq!(st.history.undo_label(), Some("Modify Pattern Fill Layer"));
    s.undo();
    assert_eq!(*s.active().unwrap().doc, *original);
    s.redo();
    assert_eq!(*s.active().unwrap().doc, *changed);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Modify Pattern Fill Layer"));
}
