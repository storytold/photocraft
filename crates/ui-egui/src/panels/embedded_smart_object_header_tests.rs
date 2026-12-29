//! A placed file inside a PSD uses the same header as a converted layer (#31365).

use photocraft_doc::{LayerContent, Metadata, SmartSource};
use photocraft_io::linked::{LinkedFile, encode_linked_file};
use serde_json::json;
use std::sync::Arc;

#[test]
fn only_embedded_sources_get_the_embedded_header() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width":24, "height":24})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    session.execute("edit.fill", json!({"contents":"color", "color":"#114477"})).unwrap();
    session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let state = session.active().unwrap();
    let mut layer = state.doc.layer(state.active_layer.unwrap()).unwrap().clone();
    let mut metadata = Metadata::default();
    assert_eq!(super::kind_label(&layer, &metadata), "Embedded Smart Object");

    let LayerContent::Smart(smart) = &mut layer.content else { panic!("expected a smart object") };
    let file = LinkedFile { uuid: "source-id".into(), file_name: "source.png".into(), bytes: vec![1, 2, 3] };
    smart.source = SmartSource::Linked { path: file.uuid.clone() };
    assert_eq!(super::kind_label(&layer, &metadata), "Smart Object Layer");
    metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", Arc::new(encode_linked_file(&file))));
    assert_eq!(super::kind_label(&layer, &metadata), "Embedded Smart Object");
}
