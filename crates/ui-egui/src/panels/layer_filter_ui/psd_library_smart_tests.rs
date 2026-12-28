//! The Smart Object filter over an opened PSD with a smart object linked to a library graphic
//! (#18654): the linked-locally, missing and embedded buttons do not list it. (The library button
//! itself is #18181.)

use std::sync::Arc;

use craft::layers::ui::filter::{FilterBy, SmartKind};
use photocraft_doc::{Document, LayerContent, SmartSource};
use photocraft_io::linked::{LibraryLink, encode_library_linked_file};
use serde_json::json;

use super::tests::{filter, listed_app};
use crate::PhotocraftApp;

fn save_and_open(doc: &Document, directory: &tempfile::TempDir) -> Document {
    let options = photocraft_io::ExportOptions { read_linked_files: true, document_path: Some(directory.path().join("reopened.psd")), ..Default::default() };
    let out = photocraft_io::export(doc, "psd", &options).unwrap();
    photocraft_io::import("reopened.psd", &out.bytes).unwrap().document
}

/// "Library art", "Linked art" and "Embedded art": three placed copies of a PNG, saved as PSD and
/// opened again; "Library art"'s item is then made a link to a library graphic and "Linked art"'s a
/// link to a local file, and the document is saved and opened once more.
fn reopened_psd() -> Document {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("art.png");
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "#ff0000"})).unwrap();
    s.execute("file.saveACopy", json!({"path": file.to_string_lossy(), "layers": false})).unwrap();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    for (command, name) in [("file.placeEmbedded", "Embedded art"), ("file.placeLinked", "Linked art"), ("file.placeEmbedded", "Library art")] {
        s.execute(command, json!({"path": file.to_string_lossy()})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap().0;
        s.execute("layer.setProps", json!({"layer": id, "name": name})).unwrap();
    }
    let mut doc = save_and_open(&s.active().unwrap().doc, &directory);
    let link = LibraryLink {
        element_reference: "cloud-asset://library.example/assets/0f1e2d3c-graphic".into(),
        name: "Logo".into(),
        library_name: "Brand assets".into(),
        date_modified: None,
    };
    let library = uuid(&doc, "Library art");
    let linked = uuid(&doc, "Linked art");
    let (_, _, data) = doc.metadata.psd_global_blocks.iter_mut().find(|(_, k, _)| k == b"lnk2").unwrap();
    let mut bytes = data.as_ref().clone();
    // "Linked art": an external item linked to a local file.
    let mut pascal = vec![u8::try_from(linked.len()).unwrap()];
    pascal.extend(linked.as_bytes());
    let at = bytes.windows(pascal.len()).position(|w| w == pascal.as_slice()).unwrap() - 8;
    assert_eq!(&bytes[at..at + 4], b"liFD");
    bytes[at..at + 4].copy_from_slice(b"liFE");
    // "Library art": an external item linked to a library graphic.
    let mut bytes = photocraft_io::linked::rebuild_block(&bytes, &|u: &str| u != library.as_str(), &[]).expect("the embedded item is dropped");
    bytes.extend(encode_library_linked_file(&library, "Logo.png", &link));
    *data = Arc::new(bytes);
    save_and_open(&doc, &directory)
}

fn uuid(doc: &Document, name: &str) -> String {
    let (_, _, layer) = doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap();
    let LayerContent::Smart(sm) = &layer.content else { panic!("{name} is not a smart object") };
    let SmartSource::Linked { path } = &sm.source else { panic!("PSD import keeps the uuid as the path") };
    path.clone()
}

fn by_smart(app: &mut PhotocraftApp, smart: &[SmartKind]) -> Vec<String> {
    app.ui.layer_filter = filter(FilterBy::SmartObject, |f| f.smart = smart.to_vec());
    listed_app(app)
}

#[test]
fn a_library_linked_smart_object_is_not_listed_as_linked_locally_missing_or_embedded() {
    let directory = tempfile::tempdir().unwrap();
    let mut s = photocraft_engine::Session::new();
    s.add_document(reopened_psd(), Some(directory.path().join("opened.psd").to_string_lossy().into_owned()));
    let mut app = PhotocraftApp::new(s, crate::Services::default());
    assert_eq!(by_smart(&mut app, &[SmartKind::Linked]), ["Linked art"], "only the local link is linked locally");
    assert_eq!(by_smart(&mut app, &[SmartKind::Embedded]), ["Embedded art"]);
    assert_eq!(by_smart(&mut app, &[SmartKind::Linked, SmartKind::Missing, SmartKind::Embedded]), ["Linked art", "Embedded art"]);

    // A look for the linked files finds neither item's file next to the document: the local link
    // is missing, the library link is still not.
    app.session.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
    assert_eq!(by_smart(&mut app, &[SmartKind::Missing]), ["Linked art"], "a library link is not a missing file");
    assert!(by_smart(&mut app, &[SmartKind::Linked]).is_empty());
}
