//! The Smart Object filter over an opened PSD (#18653): a file embedded in the PSD is listed by the
//! embedded button only; one linked to a local file by the linked button.

use std::sync::Arc;

use craft::layers::ui::filter::{FilterBy, FilterObject, SmartKind};
use photocraft_doc::{Document, LayerContent, SmartSource};
use serde_json::json;

use super::tests::{filter, listed_app};
use crate::PhotocraftApp;

/// "Linked art" and "Embedded art", both embedded copies of a PNG, saved as PSD and opened again
/// (PSD export embeds a linked file).
fn reopened_psd() -> Document {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("art.png");
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "#ff0000"})).unwrap();
    s.execute("file.saveACopy", json!({"path": file.to_string_lossy(), "layers": false})).unwrap();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    for (command, name) in [("file.placeEmbedded", "Embedded art"), ("file.placeLinked", "Linked art")] {
        s.execute(command, json!({"path": file.to_string_lossy()})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap().0;
        s.execute("layer.setProps", json!({"layer": id, "name": name})).unwrap();
    }
    let options = photocraft_io::ExportOptions { read_linked_files: true, document_path: Some(directory.path().join("reopened.psd")), ..Default::default() };
    let out = photocraft_io::export(&s.active().unwrap().doc, "psd", &options).unwrap();
    photocraft_io::import("reopened.psd", &out.bytes).unwrap().document
}

/// Turns the embedded (`liFD`) item of the smart object `name` into an external (`liFE`) one: a
/// smart object linked to a local file.
fn make_external(doc: &mut Document, name: &str) {
    let (_, _, layer) = doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap();
    let LayerContent::Smart(sm) = &layer.content else { panic!("{name} is not a smart object") };
    let SmartSource::Linked { path } = sm.source.clone() else { panic!("PSD import keeps the uuid as the path") };
    let mut pascal = vec![u8::try_from(path.len()).unwrap()];
    pascal.extend(path.as_bytes());
    let (_, _, data) = doc.metadata.psd_global_blocks.iter_mut().find(|(_, k, _)| k == b"lnk2").unwrap();
    let at = data.windows(pascal.len()).position(|w| w == pascal.as_slice()).unwrap() - 8;
    let mut bytes = data.as_ref().clone();
    assert_eq!(&bytes[at..at + 4], b"liFD");
    bytes[at..at + 4].copy_from_slice(b"liFE");
    *data = Arc::new(bytes);
}

fn by_smart(app: &mut PhotocraftApp, smart: &[SmartKind]) -> Vec<String> {
    app.ui.layer_filter = filter(FilterBy::SmartObject, |f| f.smart = smart.to_vec());
    listed_app(app)
}

fn app_with(doc: Document) -> Box<PhotocraftApp> {
    let mut s = photocraft_engine::Session::new();
    s.add_document(doc, None);
    PhotocraftApp::new(s, crate::Services::default())
}

#[test]
fn smart_objects_embedded_in_an_opened_psd_list_as_embedded() {
    let mut app = app_with(reopened_psd());
    app.run("layer.smartObjects.updateChanged", json!({})).unwrap();
    assert_eq!(by_smart(&mut app, &[SmartKind::Embedded]), ["Linked art", "Embedded art"]);
    assert!(by_smart(&mut app, &[SmartKind::Linked]).is_empty(), "nothing is linked locally");
    assert!(by_smart(&mut app, &[SmartKind::Missing]).is_empty(), "nothing is missing");
}

#[test]
fn a_smart_object_linked_to_a_file_in_an_opened_psd_lists_as_linked() {
    let mut doc = reopened_psd();
    make_external(&mut doc, "Linked art");
    let mut app = app_with(doc);
    assert_eq!(by_smart(&mut app, &[SmartKind::Embedded]), ["Embedded art"]);
    assert_eq!(by_smart(&mut app, &[SmartKind::Linked]), ["Linked art"]);
    assert_eq!(by_smart(&mut app, &[SmartKind::Linked, SmartKind::Embedded]), ["Linked art", "Embedded art"]);
}

/// Objects > Linked Files agrees with the Smart Object filter: a file embedded in the PSD is not a
/// linked file (#23667).
#[test]
fn objects_linked_files_skips_smart_objects_embedded_in_an_opened_psd() {
    let objects = |app: &mut PhotocraftApp| {
        app.ui.layer_filter = filter(FilterBy::Objects, |f| f.objects = vec![FilterObject::LinkedFiles]);
        listed_app(app)
    };
    assert!(objects(&mut app_with(reopened_psd())).is_empty(), "nothing is linked to a file");
    let mut doc = reopened_psd();
    make_external(&mut doc, "Linked art");
    assert_eq!(objects(&mut app_with(doc)), ["Linked art"]);
}

/// The panel keeps its model across a filter change: a model built under the Kind filter still
/// knows which linked paths are embedded in the PSD, so switching to Smart Object > Embedded lists
/// the PSD-embedded rows right away.
#[test]
fn switching_from_kind_to_smart_object_embedded_keeps_the_psd_embedded_rows() {
    use craft::layers::ui::tree::LayerTree;
    let app = app_with(reopened_psd());
    let st = app.session.active().unwrap();
    let kind = filter(FilterBy::Kind, |_| {});
    let tree = crate::panels::layers_tree::PhotoLayers::new(&app, st, &kind, false, None);
    let embedded = filter(FilterBy::SmartObject, |f| f.smart = vec![SmartKind::Embedded]);
    let linked = filter(FilterBy::SmartObject, |f| f.smart = vec![SmartKind::Linked]);
    for name in ["Linked art", "Embedded art"] {
        let id = st.doc.walk().into_iter().find(|(_, _, l)| l.name == name).map(|(_, _, l)| l.id).unwrap();
        assert!(tree.listed(&id, &embedded), "{name} lists as embedded after the switch");
        assert!(!tree.listed(&id, &linked), "{name} is not listed as linked after the switch");
    }
}
