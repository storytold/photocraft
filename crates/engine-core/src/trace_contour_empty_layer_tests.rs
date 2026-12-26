use std::sync::Arc;

use serde_json::json;

#[test]
fn trace_contour_checks_the_named_layer_before_changing_history() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let background = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let empty = s.active().unwrap().active_layer.unwrap();
    s.execute("filter.stylize.traceContour", json!({"layer": background.0})).unwrap();
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    let state = s.active().unwrap();
    let (doc, steps, journal) = (state.doc.clone(), state.history.past_len(), s.journal.clone());

    let error = s.execute("filter.stylize.traceContour", json!({"layer": empty.0})).unwrap_err();
    assert!(error.to_string().ends_with("Could not complete the Trace Contour command because the selected area is empty."));
    let state = s.active().unwrap();
    assert!(Arc::ptr_eq(&doc, &state.doc));
    assert_eq!(state.history.past_len(), steps);
    assert_eq!(s.journal, journal);
}
