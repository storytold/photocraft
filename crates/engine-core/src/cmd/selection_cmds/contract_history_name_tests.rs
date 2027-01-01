//! #26976: Contract records one step even if the selection stays the same or vanishes.

use serde_json::json;

#[test]
fn contract_records_one_step_for_an_unchanged_or_empty_result() {
    for (command, params) in [("select.all", json!({})), ("select.rect", json!({"x": 8, "y": 8, "width": 2, "height": 2}))] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
        s.execute(command, params).unwrap();
        let before = s.active().unwrap().history.past_len();
        s.execute("select.modify.contract", json!({"radius": 3, "applyAtCanvasBounds": false})).unwrap();

        let st = s.active().unwrap();
        if command == "select.all" {
            assert!(st.doc.selection.as_ref().unwrap().read_region(st.doc.bounds()).iter().all(|&v| v == 1.0));
        } else {
            assert!(st.doc.selection.is_none());
        }
        assert_eq!(st.history.past_len(), before + 1, "{command}");
        assert_eq!(st.history.undo_label(), Some("Contract"), "{command}");
    }
}
