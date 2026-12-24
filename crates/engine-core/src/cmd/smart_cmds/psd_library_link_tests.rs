//! A smart object linked to a library graphic in an opened PSD (#18654): PhotoCraft has no library
//! service, so Update Modified Content says it is not supported instead of acting, and the layer
//! keeps the pixels the file stores for it.

use std::sync::Arc;

use photocraft_doc::{Affine, ColorMode, Document, Layer, LayerContent, SampleType, SmartObject, SmartSource, Surface};
use photocraft_geom::Size;
use photocraft_io::linked::{LibraryLink, encode_library_linked_file, library_link};
use serde_json::json;

use crate::Session;

const UPDATE: &str = "layer.smartObjects.updateModifiedContent";

fn graphic() -> LibraryLink {
    LibraryLink {
        element_reference: "cloud-asset://library.example/assets/0f1e2d3c-graphic".into(),
        name: "Logo".into(),
        library_name: "Brand assets".into(),
        date_modified: Some(1_765_000_000_000.0),
    }
}

fn psd_round_trip(doc: &Document) -> Document {
    let out = photocraft_io::export(doc, "psd", &photocraft_io::ExportOptions::default()).unwrap();
    photocraft_io::import("reopened.psd", &out.bytes).unwrap().document
}

fn uuid(doc: &Document) -> String {
    let LayerContent::Smart(sm) = &doc.layers[0].content else { panic!("not a smart object") };
    let SmartSource::Linked { path } = &sm.source else { panic!("PSD import keeps the uuid as the path") };
    path.clone()
}

/// A document whose one smart object is linked to a library graphic, as opened from a PSD: an
/// embedded smart object saved as PSD, its linked-layer item replaced by a library-linked one, saved
/// and opened again.
fn opened_with_library_link() -> Document {
    let mut contents = Document::new("contents", Size::new(2, 2), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Surface::new(contents.pixel_format());
    pixels.fill_rect(contents.bounds(), &[0.5, 0.5, 0.5, 1.0]);
    contents.layers.push(Layer::new("pixels", LayerContent::Raster(pixels.clone())));
    let bytes = photocraft_format::save_to_bytes(&contents, &Default::default()).unwrap();
    let source = SmartSource::Embedded { file_name: "contents.pcraft".into(), bytes: Arc::new(bytes) };
    let mut doc = Document::new("smart", Size::new(4, 4), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(Layer::new("Library", LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, Some(pixels)))));
    let mut saved = psd_round_trip(&doc);
    let id = uuid(&saved);
    let record = encode_library_linked_file(&id, "Logo.png", &graphic());
    let (_, _, data) = saved.metadata.psd_global_blocks.iter_mut().find(|(_, k, _)| k == b"lnk2").unwrap();
    let mut rebuilt = photocraft_io::linked::rebuild_block(data.as_slice(), &|u: &str| u != id.as_str(), &[]).expect("the embedded item is dropped");
    rebuilt.extend(&record);
    *data = Arc::new(rebuilt);
    psd_round_trip(&saved)
}

fn session_with(doc: Document) -> Session {
    let mut s = crate::session();
    s.add_document(doc, None);
    let id = s.active().unwrap().doc.layers[0].id;
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    s
}

#[test]
fn updating_a_library_linked_smart_object_says_it_is_not_supported() {
    let mut s = session_with(opened_with_library_link());
    let id = uuid(&s.active().unwrap().doc);
    assert_eq!(library_link(&s.active().unwrap().doc.metadata, &id), Some(graphic()), "the opened smart object is linked to the library graphic");
    let pixel = |s: &Session| {
        let LayerContent::Smart(sm) = &s.active().unwrap().doc.layers[0].content else { panic!("not a smart object") };
        sm.cache.as_ref().expect("the stored pixels").pixel(0, 0)
    };
    let (shown, steps) = (pixel(&s), s.active().unwrap().history.past_len());
    assert!(s.is_enabled(UPDATE), "the command is there for a linked smart object");
    let err = s.execute(UPDATE, json!({})).unwrap_err().to_string();
    assert!(err.contains("library") && err.contains("not supported"), "the refusal says why: {err}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "nothing is recorded");
    assert_eq!(pixel(&s), shown, "the layer keeps the pixels stored in the file");
    assert_eq!(library_link(&s.active().unwrap().doc.metadata, &id), Some(graphic()), "and its link");
}
