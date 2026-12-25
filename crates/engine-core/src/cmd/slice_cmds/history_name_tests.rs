//! Drawing a slice is one "New Slice" history step (#26597).

use serde_json::json;

#[test]
fn a_new_slice_is_one_new_slice_step_and_one_undo_removes_it() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    let before = s.active().unwrap().history.past_len();
    s.execute("slice.new", json!({"rect": [5, 5, 10, 10]})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), before + 1);
    assert_eq!(st.history.entries().last().map(|e| e.as_str()), Some("New Slice"));
    assert_eq!(st.doc.slices.list.len(), 1);
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.slices.list.is_empty());
}
