//! A smart object linked to a library graphic in an opened PSD keeps that link, renders from the
//! pixels stored in the file and is saved with the link unchanged (#18654). PSD import keeps it as
//! `Linked { path: <uuid> }`, with the external (`liFE`) item raw in the preserved linked-layer
//! block; `linked::library_link` reads the link from that item.

use std::sync::Arc;

use photocraft_doc::{Affine, ColorMode, Document, Layer, LayerContent, Metadata, SampleType, SmartObject, SmartSource};
use photocraft_geom::Size;
use photocraft_raster::Surface;

use crate::linked::{LibraryLink, embedded_uuids, encode_library_linked_file, is_embedded, is_library_linked, library_link, library_uuids};

/// A smart object embedding a 2×2 PhotoCraft document filled with `grey`.
fn smart_layer(name: &str, grey: f32) -> Layer {
    let mut contents = Document::new("contents", Size::new(2, 2), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Surface::new(contents.pixel_format());
    pixels.fill_rect(contents.bounds(), &[grey, grey, grey, 1.0]);
    contents.layers.push(Layer::new("pixels", LayerContent::Raster(pixels.clone())));
    let bytes = photocraft_format::save_to_bytes(&contents, &Default::default()).unwrap();
    let source = SmartSource::Embedded { file_name: format!("{name}.pcraft"), bytes: Arc::new(bytes) };
    Layer::new(name, LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, Some(pixels))))
}

/// Saves `doc` as PSD and opens it again.
fn psd_round_trip(doc: &Document) -> Document {
    let out = crate::export(doc, "psd", &crate::ExportOptions::default()).unwrap();
    crate::import("reopened.psd", &out.bytes).unwrap().document
}

/// The smart object named `name`.
fn smart<'a>(doc: &'a Document, name: &str) -> &'a SmartObject {
    let (_, _, layer) = doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap();
    let LayerContent::Smart(sm) = &layer.content else { panic!("{name} is not a smart object") };
    sm
}

/// The uuid PSD import keeps as the smart object's path.
fn uuid(doc: &Document, name: &str) -> String {
    let SmartSource::Linked { path } = &smart(doc, name).source else { panic!("PSD import keeps the uuid as the path") };
    path.clone()
}

fn graphic() -> LibraryLink {
    LibraryLink {
        element_reference: "cloud-asset://library.example/assets/0f1e2d3c-graphic".into(),
        name: "Logo".into(),
        library_name: "Brand assets".into(),
        date_modified: Some(1_765_000_000_000.0),
    }
}

/// Replaces the linked-layer item of the smart object `name` with an external item linked to
/// `link`, as a smart object placed from a library is stored. Returns the new record.
fn link_to_library(doc: &mut Document, name: &str, link: &LibraryLink) -> Vec<u8> {
    let id = uuid(doc, name);
    let record = encode_library_linked_file(&id, "Logo.png", link);
    let mut done = false;
    for (_, key, data) in &mut doc.metadata.psd_global_blocks {
        if !matches!(&*key, b"lnk2" | b"lnk3" | b"lnkD") || !craft_psd::smart::linked_uuids(data.as_slice()).contains(&id) {
            continue;
        }
        let rebuilt = craft_psd::smart::rebuild_linked_block(data.as_slice(), &|u: &str| u != id.as_str(), std::slice::from_ref(&record)).unwrap();
        *data = Arc::new(rebuilt);
        done = true;
    }
    assert!(done, "no linked-layer item {id}");
    record
}

/// The item (record without its length field and padding) with uuid `id` in the document's
/// linked-layer blocks.
fn item_of(meta: &Metadata, id: &str) -> Vec<u8> {
    meta.psd_global_blocks
        .iter()
        .filter(|(_, k, _)| matches!(k, b"lnk2" | b"lnk3" | b"lnkD"))
        .flat_map(|(_, _, data)| craft_psd::smart::iter_linked_records(data))
        .find(|record| record.uuid_str() == Some(id))
        .and_then(|record| record.item())
        .unwrap()
        .to_vec()
}

/// The item of a framed record.
fn item(record: &[u8]) -> Vec<u8> {
    craft_psd::smart::iter_linked_records(record).next().and_then(|r| r.item()).unwrap().to_vec()
}

/// A document with a smart object linked to a library graphic ("Library") and an embedded one,
/// as a PSD the reference application saved would open, and the document before the link.
fn opened_with_library_link() -> (Document, Document) {
    let mut doc = Document::new("smart", Size::new(4, 4), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(smart_layer("Embedded", 0.25));
    doc.layers.push(smart_layer("Library", 0.75));
    let mut saved = psd_round_trip(&doc);
    link_to_library(&mut saved, "Library", &graphic());
    (psd_round_trip(&saved), doc)
}

#[test]
fn a_library_linked_smart_object_keeps_its_link_when_opened() {
    let (opened, before) = opened_with_library_link();
    let id = uuid(&opened, "Library");
    assert_eq!(library_link(&opened.metadata, &id), Some(graphic()), "address, name, library name and date read back");
    let library = &smart(&opened, "Library").source;
    assert!(is_library_linked(&opened.metadata, library));
    assert!(!is_embedded(&opened.metadata, library), "a library link is not embedded");
    assert!(!embedded_uuids(&opened.metadata).contains(&id));
    assert_eq!(library_uuids(&opened.metadata), [id].into_iter().collect());

    let embedded = &smart(&opened, "Embedded").source;
    assert!(!is_library_linked(&opened.metadata, embedded), "an embedded file has no library link");
    assert!(is_embedded(&opened.metadata, embedded));

    // No library is reached: the layer shows the pixels the file stores for it.
    let shown = smart(&opened, "Library").cache.as_ref().expect("the stored pixels").pixel(0, 0);
    let stored = smart(&before, "Library").cache.as_ref().unwrap().pixel(0, 0);
    let other = smart(&before, "Embedded").cache.as_ref().unwrap().pixel(0, 0);
    let close = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01);
    assert!(close(&shown, &stored), "{shown:?} is the stored preview {stored:?}");
    assert!(!close(&shown, &other), "and not another layer's pixels {other:?}");
}

#[test]
fn saving_writes_the_library_link_back_unchanged() {
    let mut doc = Document::new("smart", Size::new(4, 4), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(smart_layer("Library", 0.75));
    let mut saved = psd_round_trip(&doc);
    let record = link_to_library(&mut saved, "Library", &graphic());
    let id = uuid(&saved, "Library");
    let mut opened = saved;
    for round in 1..=2 {
        opened = psd_round_trip(&opened);
        assert_eq!(uuid(&opened, "Library"), id, "round {round}: the smart object keeps its item");
        assert_eq!(item_of(&opened.metadata, &id), item(&record), "round {round}: the item is written back byte for byte");
        assert_eq!(library_link(&opened.metadata, &id), Some(graphic()), "round {round}");
    }
}

#[test]
fn file_links_and_damaged_items_give_no_library_link() {
    let block = |data: Vec<u8>| Metadata { psd_global_blocks: vec![(*b"8BIM", *b"lnk2", Arc::new(data))], ..Metadata::default() };
    // An external item may sit in an `lnkE` block too.
    let external =
        Metadata { psd_global_blocks: vec![(*b"8BIM", *b"lnkE", Arc::new(encode_library_linked_file("ext", "Logo.png", &graphic())))], ..Metadata::default() };
    assert_eq!(library_link(&external, "ext"), Some(graphic()), "a library item in an lnkE block");
    assert_eq!(library_uuids(&external), ["ext".to_string()].into_iter().collect());
    // An item linked to a local file names no library graphic.
    let local = LibraryLink { element_reference: String::new(), ..graphic() };
    let meta = block(encode_library_linked_file("local", "photo.png", &local));
    assert_eq!(library_link(&meta, "local"), None, "no address: linked to a file");
    assert!(library_uuids(&meta).is_empty());
    assert!(!is_library_linked(&meta, &SmartSource::Linked { path: "local".into() }));
    // An embedded item, even under an external kind, is no library link.
    let mut flipped = crate::linked::encode_linked_file(&crate::linked::LinkedFile { uuid: "flip".into(), file_name: "a.png".into(), bytes: vec![7; 9] });
    flipped[8..12].copy_from_slice(b"liFE");
    assert_eq!(library_link(&block(flipped), "flip"), None);
    assert_eq!(library_link(&Metadata::default(), ""), None);

    // A record cut anywhere reads as the same link or none, never another; no change panics.
    let record = encode_library_linked_file("lib", "Logo.png", &graphic());
    for n in 0..record.len() {
        let read = library_link(&block(record[..n].to_vec()), "lib");
        assert!(read.is_none() || read == Some(graphic()), "cut at {n}: {read:?}");
    }
    for at in 0..record.len() {
        for byte in [0, 0x80, 0xff] {
            let mut changed = record.clone();
            changed[at] = byte;
            let meta = block(changed);
            let _ = library_link(&meta, "lib");
            let _ = library_uuids(&meta);
        }
    }
}
