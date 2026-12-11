use std::sync::Arc;

use super::*;

const CMD: &str = "image.calculations";

fn doc_of(s: &Session) -> Arc<Document> {
    s.active().unwrap().doc.clone()
}

fn new_doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "background": "white"})).unwrap();
    s
}

#[test]
fn no_document_disables_calculations() {
    let mut s = crate::session();
    assert!(!s.is_enabled(CMD));
    let err = s.execute(CMD, json!({})).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(id, reason) if id == CMD && !reason.is_empty()), "got {err}");
}

#[test]
fn group_layer_disables_calculations_and_refuses_to_run() {
    let mut s = new_doc();
    s.execute("layer.new.layer", json!({"name": "Base"})).unwrap();
    s.execute("layer.groupLayers", json!({"name": "G"})).unwrap();

    let st = s.active().unwrap();
    let active = st.active_layer.and_then(|id| st.doc.layer(id)).unwrap();
    assert_eq!(active.name, "G");
    assert!(matches!(active.content, LayerContent::Group(_)));

    let before = doc_of(&s);
    let history = s.active().unwrap().history.past_len();
    let channels_before = before.channels.len();

    assert!(!s.is_enabled(CMD), "image.calculations must be disabled when a layer group is active");
    let err = s.execute(CMD, json!({"source1": {"channel": "composite"}, "source2": {"channel": "composite"}})).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(id, reason) if id == CMD && !reason.is_empty()), "expected EngineError::Disabled with reason, got {err}");
    assert!(Arc::ptr_eq(&before, &doc_of(&s)), "document must be unchanged");
    assert_eq!(doc_of(&s).channels.len(), channels_before);
    assert_eq!(s.active().unwrap().history.past_len(), history);
}
