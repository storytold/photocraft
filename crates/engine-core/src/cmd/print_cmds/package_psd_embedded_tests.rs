//! PSD-embedded smart objects are represented as Linked UUID sources, but their bytes live in the
//! document's preserved `lnk2` blocks. Package must leave those sources in the document rather
//! than treating UUIDs as missing files.

use super::*;
use photocraft_doc::{Affine, Layer, SmartObject, SmartSource};
use std::sync::Arc;

fn temp_dir() -> (tempfile::TempDir, String) {
    let root = tempfile::Builder::new().prefix("photocraft-package-psd-").tempdir().unwrap();
    let path = root.path().to_string_lossy().replace('\\', "/");
    (root, path)
}

#[test]
fn package_skips_psd_embedded_sources_but_collects_external_links() {
    let (_root, dir) = temp_dir();
    let external = format!("{dir}/external.png");
    let mut source = crate::session();
    source.execute("file.new", json!({"width": 4, "height": 4, "background": "#336699"})).unwrap();
    crate::file_cmds::save_doc(&source.active().unwrap().doc, &external, None).unwrap();

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "#ffffff"})).unwrap();
    s.edit("PSD embedded and external links", |doc, active| {
        let embedded = photocraft_io::linked::LinkedFile { uuid: "embedded-uuid".into(), file_name: "embedded.pcraft".into(), bytes: vec![1, 2, 3] };
        let block = photocraft_io::linked::encode_linked_file(&embedded);
        doc.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", Arc::new(block)));
        let embedded_layer = Layer::new("Embedded", LayerContent::Smart(SmartObject::new(SmartSource::Linked { path: embedded.uuid }, Affine::IDENTITY, None)));
        let external_layer =
            Layer::new("External", LayerContent::Smart(SmartObject::new(SmartSource::Linked { path: external.clone() }, Affine::IDENTITY, None)));
        let parent = active.unwrap();
        let embedded_id = doc.insert_above(Some(parent), embedded_layer);
        doc.insert_above(Some(embedded_id), external_layer);
        Ok(())
    })
    .unwrap();

    let result = s.execute("file.package", json!({"dir": format!("{dir}/out")})).unwrap();
    assert_eq!(result["missing"], json!([]));
    assert_eq!(result["links"].as_array().unwrap().len(), 1);
    assert!(result["links"][0].as_str().unwrap().ends_with("Links/external.png"));

    let packaged_path = result["document"].as_str().unwrap();
    let packaged = photocraft_io::import("packaged.pcraft", &std::fs::read(packaged_path).unwrap()).unwrap().document;
    let embedded_sources: Vec<String> = packaged
        .walk()
        .iter()
        .filter_map(|(_, _, layer)| match &layer.content {
            LayerContent::Smart(smart) => match &smart.source {
                SmartSource::Linked { path } if path == "embedded-uuid" => Some(path.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(embedded_sources, vec!["embedded-uuid"]);
    let (_, payload) = photocraft_io::linked::embedded_payload(&packaged.metadata, "embedded-uuid").expect("the embedded payload survives packaging");
    assert_eq!(payload, [1, 2, 3]);
}

/// Writes a 4 x 4 solid PNG at `<dir>/<name>` and returns its path and raw PNG bytes.
fn write_png(dir: &str, name: &str) -> (String, Vec<u8>) {
    let path = format!("{dir}/{name}");
    let mut src = crate::session();
    src.execute("file.new", json!({"width": 4, "height": 4, "background": "#cc2244"})).unwrap();
    let (bytes, _) = crate::file_cmds::encode(&src.active().unwrap().doc, &path, None).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    (path, bytes)
}

/// Encodes a `.pcraft` document containing one smart object layer with `source` (and optional `lnk2` block).
fn pcraft_with(source: SmartSource, lnk2: Option<Vec<u8>>) -> Vec<u8> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 20, "background": "#ffffff"})).unwrap();
    s.edit("Smart object", |doc, active| {
        if let Some(block) = lnk2 {
            doc.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", Arc::new(block)));
        }
        let layer = Layer::new("Inner", LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, None)));
        doc.insert_above(*active, layer);
        Ok(())
    })
    .unwrap();
    crate::file_cmds::encode(&s.active().unwrap().doc, "inner.pcraft", None).unwrap().0
}

/// All filesystem link paths reachable through both `SmartSource::Embedded` and PSD-resident payloads.
fn all_external_links(doc: &Document) -> Vec<String> {
    let mut found = Vec::new();
    for (_, _, layer) in doc.walk() {
        let LayerContent::Smart(so) = &layer.content else { continue };
        match &so.source {
            SmartSource::Linked { path } => {
                if let Some((name, payload)) = photocraft_io::linked::embedded_payload(&doc.metadata, path) {
                    if let Ok(inner) = crate::file_cmds::import(&name, payload) {
                        found.extend(all_external_links(&inner));
                    }
                } else {
                    found.push(path.clone());
                }
            }
            SmartSource::Embedded { file_name, bytes } => {
                if let Ok(inner) = crate::file_cmds::import(file_name, bytes) {
                    found.extend(all_external_links(&inner));
                }
            }
        }
    }
    found
}

#[test]
fn package_collects_and_repoints_links_inside_psd_resident_payload() {
    let (_root, dir) = temp_dir();
    let (external, png_bytes) = write_png(&dir, "art.png");
    let inner_pcraft = pcraft_with(SmartSource::Linked { path: external.clone() }, None);

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "#ffffff"})).unwrap();
    s.edit("PSD resident smart objects", |doc, active| {
        let pcraft_item = photocraft_io::linked::LinkedFile { uuid: "pcraft-uuid".into(), file_name: "inner.pcraft".into(), bytes: inner_pcraft.clone() };
        let png_item = photocraft_io::linked::LinkedFile { uuid: "png-uuid".into(), file_name: "raw.png".into(), bytes: png_bytes.clone() };
        let mut block = photocraft_io::linked::encode_linked_file(&pcraft_item);
        block.extend(photocraft_io::linked::encode_linked_file(&png_item));
        doc.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", Arc::new(block)));

        let parent = active.unwrap();
        let a = doc.insert_above(
            Some(parent),
            Layer::new("Resident A", LayerContent::Smart(SmartObject::new(SmartSource::Linked { path: "pcraft-uuid".into() }, Affine::IDENTITY, None))),
        );
        let b = doc.insert_above(
            Some(a),
            Layer::new("Resident B", LayerContent::Smart(SmartObject::new(SmartSource::Linked { path: "pcraft-uuid".into() }, Affine::IDENTITY, None))),
        );
        doc.insert_above(
            Some(b),
            Layer::new("Resident PNG", LayerContent::Smart(SmartObject::new(SmartSource::Linked { path: "png-uuid".into() }, Affine::IDENTITY, None))),
        );
        Ok(())
    })
    .unwrap();

    let before = (*s.active().unwrap().doc).clone();
    let result = s.execute("file.package", json!({"dir": format!("{dir}/out")})).unwrap();
    assert_eq!(result["missing"], json!([]));
    let copied: Vec<String> = result["links"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(copied.len(), 1, "shared resident payload copies its linked file once: {copied:?}");
    let copy = &copied[0];
    assert!(copy.ends_with("Links/art.png") && std::path::Path::new(copy).is_file(), "copied into Links: {copy}");

    let packaged_path = result["document"].as_str().unwrap();
    let packaged = photocraft_io::import("packaged.pcraft", &std::fs::read(packaged_path).unwrap()).unwrap().document;
    // Both layers sharing `pcraft-uuid` now resolve to the packaged copy, while `png-uuid` stays untouched.
    assert_eq!(all_external_links(&packaged), vec![copy.clone(), copy.clone()]);
    let (png_name, kept_png) = photocraft_io::linked::embedded_payload(&packaged.metadata, "png-uuid").expect("raw PNG resident payload survives");
    assert_eq!(png_name, "raw.png");
    assert_eq!(kept_png, png_bytes.as_slice());

    // The open document is untouched and still points at the original external path.
    assert_eq!(*s.active().unwrap().doc, before);
    assert_eq!(all_external_links(&s.active().unwrap().doc), vec![external.clone(), external]);
}

#[test]
fn package_collects_links_inside_nested_psd_resident_payload_and_respects_depth_limit() {
    let (_root, dir) = temp_dir();
    let (external, _) = write_png(&dir, "nested.png");
    let leaf_pcraft = pcraft_with(SmartSource::Linked { path: external.clone() }, None);
    let leaf_block = photocraft_io::linked::encode_linked_file(&photocraft_io::linked::LinkedFile {
        uuid: "nested-uuid".into(),
        file_name: "leaf.pcraft".into(),
        bytes: leaf_pcraft,
    });
    let mid_pcraft = pcraft_with(SmartSource::Linked { path: "nested-uuid".into() }, Some(leaf_block));

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "#ffffff"})).unwrap();
    s.edit("Embedded containing resident", |doc, active| {
        let source = SmartSource::Embedded { file_name: "mid.pcraft".into(), bytes: Arc::new(mid_pcraft) };
        doc.insert_above(*active, Layer::new("Outer", LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, None))));
        Ok(())
    })
    .unwrap();

    let result = s.execute("file.package", json!({"dir": format!("{dir}/out")})).unwrap();
    assert_eq!(result["missing"], json!([]));
    let copied: Vec<String> = result["links"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(copied.len(), 1);
    assert!(copied[0].ends_with("Links/nested.png"));
    let packaged_path = result["document"].as_str().unwrap();
    let packaged = photocraft_io::import("packaged.pcraft", &std::fs::read(packaged_path).unwrap()).unwrap().document;
    assert_eq!(all_external_links(&packaged), copied);

    // A resident payload chain deeper than MAX_EMBEDDED_DEPTH stops cleanly without collecting the leaf link.
    let mut payload = pcraft_with(SmartSource::Linked { path: external }, None);
    for i in 0..=MAX_EMBEDDED_DEPTH {
        let uuid = format!("deep-{i}");
        let block = photocraft_io::linked::encode_linked_file(&photocraft_io::linked::LinkedFile {
            uuid: uuid.clone(),
            file_name: format!("level-{i}.pcraft"),
            bytes: payload,
        });
        payload = pcraft_with(SmartSource::Linked { path: uuid }, Some(block));
    }
    let mut deep = crate::session();
    deep.execute("file.new", json!({"width": 40, "height": 30, "background": "#ffffff"})).unwrap();
    deep.edit("Deep resident chain", |doc, active| {
        let block = photocraft_io::linked::encode_linked_file(&photocraft_io::linked::LinkedFile {
            uuid: "top-deep".into(),
            file_name: "top.pcraft".into(),
            bytes: payload,
        });
        doc.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", Arc::new(block)));
        doc.insert_above(
            *active,
            Layer::new("Deep", LayerContent::Smart(SmartObject::new(SmartSource::Linked { path: "top-deep".into() }, Affine::IDENTITY, None))),
        );
        Ok(())
    })
    .unwrap();
    let deep_result = deep.execute("file.package", json!({"dir": format!("{dir}/deep-out")})).unwrap();
    assert_eq!(deep_result["missing"], json!([]));
    assert_eq!(deep_result["links"], json!([]));
}

#[test]
fn package_replaces_psd_resident_payload_before_incomplete_tail() {
    let (_root, dir) = temp_dir();
    let (external, png_bytes) = write_png(&dir, "art.png");
    let inner_pcraft = pcraft_with(SmartSource::Linked { path: external.clone() }, None);
    let sibling_raw = photocraft_io::linked::encode_linked_file(&photocraft_io::linked::LinkedFile {
        uuid: "png-uuid".into(),
        file_name: "raw.png".into(),
        bytes: png_bytes.clone(),
    });
    let pcraft_raw = photocraft_io::linked::encode_linked_file(&photocraft_io::linked::LinkedFile {
        uuid: "pcraft-uuid".into(),
        file_name: "inner.pcraft".into(),
        bytes: inner_pcraft,
    });
    let tail: [u8; 9] = [0, 0, 0, 0, 0, 0, 1, 0, 9];

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "#ffffff"})).unwrap();
    s.edit("PSD resident with incomplete tail", |doc, active| {
        let mut block = sibling_raw.clone();
        block.extend_from_slice(&pcraft_raw);
        block.extend_from_slice(&tail);
        doc.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", Arc::new(block)));

        let parent = active.unwrap();
        let a = doc.insert_above(
            Some(parent),
            Layer::new("Resident", LayerContent::Smart(SmartObject::new(SmartSource::Linked { path: "pcraft-uuid".into() }, Affine::IDENTITY, None))),
        );
        doc.insert_above(
            Some(a),
            Layer::new("Sibling", LayerContent::Smart(SmartObject::new(SmartSource::Linked { path: "png-uuid".into() }, Affine::IDENTITY, None))),
        );
        Ok(())
    })
    .unwrap();

    let before = (*s.active().unwrap().doc).clone();
    let result = s.execute("file.package", json!({"dir": format!("{dir}/out")})).unwrap();
    assert_eq!(result["missing"], json!([]));
    let copied: Vec<String> = result["links"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(copied.len(), 1);
    assert!(copied[0].ends_with("Links/art.png"));

    let packaged_path = result["document"].as_str().unwrap();
    let packaged = photocraft_io::import("packaged.pcraft", &std::fs::read(packaged_path).unwrap()).unwrap().document;
    let (name, payload) = photocraft_io::linked::embedded_payload(&packaged.metadata, "pcraft-uuid")
        .expect("replacement payload must remain reachable before an incomplete tail");
    assert_eq!(name, "inner.pcraft");
    assert!(!payload.is_empty());
    assert_eq!(all_external_links(&packaged), copied);

    let (_, kept_png) = photocraft_io::linked::embedded_payload(&packaged.metadata, "png-uuid").expect("sibling payload survives");
    assert_eq!(kept_png, png_bytes.as_slice());
    let (_, _, lnk2) = packaged.metadata.psd_global_blocks.iter().find(|(_, k, _)| k == b"lnk2").expect("lnk2 block survives");
    assert!(lnk2.starts_with(&sibling_raw), "sibling record keeps its raw bytes");
    assert!(lnk2.ends_with(&tail), "incomplete tail stays last");

    assert_eq!(*s.active().unwrap().doc, before);
}
