//! Calculations stays enabled for type, smart-object, hidden and locked active layers.
use std::sync::Arc;

use photocraft_doc::{Document, LayerId};
use photocraft_engine::Session;
use serde_json::json;

const CMD: &str = "image.calculations";

fn doc_of(s: &Session) -> Arc<Document> {
    s.active().unwrap().doc.clone()
}

fn new_doc() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 40, "height": 20, "background": "white"})).unwrap();
    s
}

#[test]
fn type_smart_hidden_and_locked_layers_keep_calculations_enabled() {
    // Type layer
    let mut s = new_doc();
    s.execute("type.create", json!({"x": 4, "y": 12, "text": "Hi", "size": 10})).unwrap();
    assert!(s.is_enabled(CMD), "type layer keeps image.calculations enabled");
    s.execute(CMD, json!({"source1": {"channel": "composite"}, "source2": {"channel": "composite"}})).unwrap();
    assert_eq!(doc_of(&s).channels.len(), 1);

    // Smart object
    let mut s = new_doc();
    s.execute("layer.new.layer", json!({"name": "Smart"})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert!(s.is_enabled(CMD), "smart object keeps image.calculations enabled");
    s.execute(CMD, json!({"source1": {"channel": "composite"}, "source2": {"channel": "composite"}})).unwrap();
    assert_eq!(doc_of(&s).channels.len(), 1);

    // Hidden layer
    let mut s = new_doc();
    let hidden_id = s.execute("layer.new.layer", json!({"name": "Hidden"})).unwrap()["layer"].as_u64().unwrap();
    std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).layer_mut(LayerId(hidden_id)).unwrap().visible = false;
    assert!(s.is_enabled(CMD), "hidden layer keeps image.calculations enabled");
    s.execute(CMD, json!({"source1": {"channel": "composite"}, "source2": {"channel": "composite"}})).unwrap();
    assert_eq!(doc_of(&s).channels.len(), 1);

    // Fully locked layer
    let mut s = new_doc();
    s.execute("layer.new.layer", json!({"name": "Locked"})).unwrap();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    assert!(s.is_enabled(CMD), "fully locked layer keeps image.calculations enabled");
    s.execute(CMD, json!({"source1": {"channel": "composite"}, "source2": {"channel": "composite"}})).unwrap();
    assert_eq!(doc_of(&s).channels.len(), 1);
}
