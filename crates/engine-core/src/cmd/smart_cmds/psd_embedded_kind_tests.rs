//! The commands that depend on a smart object's kind treat a file embedded in an opened PSD as
//! embedded (#18653). PSD import keeps it as `Linked { path: <uuid> }`, with the bytes in the
//! preserved linked-layer block.

use std::sync::Arc;

use photocraft_doc::{Affine, ColorMode, Document, Layer, LayerContent, SampleType, SmartObject, SmartSource, Surface};
use photocraft_geom::Size;
use serde_json::json;

use crate::Session;

/// A document whose one smart object embeds a 2×2 PhotoCraft document, saved as PSD and opened.
fn reopened_psd() -> Document {
    let mut contents = Document::new("contents", Size::new(2, 2), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Surface::new(contents.pixel_format());
    pixels.fill_rect(contents.bounds(), &[0.5, 0.5, 0.5, 1.0]);
    contents.layers.push(Layer::new("pixels", LayerContent::Raster(pixels.clone())));
    let bytes = photocraft_format::save_to_bytes(&contents, &Default::default()).unwrap();
    let source = SmartSource::Embedded { file_name: "contents.pcraft".into(), bytes: Arc::new(bytes) };
    let mut doc = Document::new("smart", Size::new(4, 4), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(Layer::new("Smart", LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, Some(pixels)))));
    let out = photocraft_io::export(&doc, "psd", &photocraft_io::ExportOptions::default()).unwrap();
    photocraft_io::import("reopened.psd", &out.bytes).unwrap().document
}

/// A session with `doc` open and its smart object active.
fn session_with(doc: Document) -> Session {
    let mut s = crate::session();
    s.add_document(doc, None);
    let id = s.active().unwrap().doc.layers[0].id;
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    s
}

/// Turns the reopened smart object's embedded (`liFD`) item into an external (`liFE`) one: a smart
/// object linked to a local file.
fn make_external(doc: &mut Document) {
    let LayerContent::Smart(sm) = &doc.layers[0].content else { panic!("not a smart object") };
    let SmartSource::Linked { path } = &sm.source else { panic!("PSD import keeps the uuid as the path") };
    let mut pascal = vec![u8::try_from(path.len()).unwrap()];
    pascal.extend(path.as_bytes());
    let (_, _, data) = doc.metadata.psd_global_blocks.iter_mut().find(|(_, k, _)| k == b"lnk2").unwrap();
    let at = data.windows(pascal.len()).position(|w| w == pascal.as_slice()).unwrap() - 8;
    let mut bytes = data.as_ref().clone();
    assert_eq!(&bytes[at..at + 4], b"liFD");
    bytes[at..at + 4].copy_from_slice(b"liFE");
    *data = Arc::new(bytes);
}

const EMBED_ALL: &str = "layer.smartObjects.embedAllLinked";
const KIND_COMMANDS: [&str; 3] = ["layer.smartObjects.convertToEmbedded", "layer.smartObjects.updateModifiedContent", EMBED_ALL];

#[test]
fn a_reopened_embedded_smart_object_is_not_linked() {
    let mut s = session_with(reopened_psd());
    for id in KIND_COMMANDS.into_iter().filter(|id| *id != EMBED_ALL) {
        assert!(!s.is_enabled(id), "{id} is off for a file embedded in the PSD");
    }
    // Embed All Linked is document-wide: enabled with any smart object (#18462), and it finds nothing to embed here.
    assert!(s.is_enabled(EMBED_ALL), "{EMBED_ALL} is on for any document with a smart object");
    let r = s.execute(EMBED_ALL, json!({})).unwrap();
    assert_eq!(r["embedded"], json!([]), "the embedded file is not counted as linked: {r}");
    assert!(crate::link_watch::linked_files(&s.active().unwrap().doc).is_empty(), "no file on disk to watch or report missing");
}

#[test]
fn a_reopened_smart_object_linked_to_a_file_stays_linked() {
    let mut doc = reopened_psd();
    make_external(&mut doc);
    let s = session_with(doc);
    for id in KIND_COMMANDS {
        assert!(s.is_enabled(id), "{id} is on for a linked smart object, as before");
    }
    assert_eq!(crate::link_watch::linked_files(&s.active().unwrap().doc).len(), 1);
}
