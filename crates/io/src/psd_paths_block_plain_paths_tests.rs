//! Plain paths in layered PSD and PSB files (#25448). All paths and documents are generated here.

use crate::{ExportOptions, export, import};
use craft_psd::PsdFile;
use craft_psd::descriptor::{UnicodeString, Value, VersionedDescriptor};
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{ClippingPath, Document, NamedPath, Path, Size, Subpath};

fn document(names: &[&str]) -> Document {
    let mut doc = Document::with_background("Paths", Size::new(32, 32), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let path = Path::new(vec![Subpath::polyline(&[(2.0, 3.0), (20.0, 18.0), (24.0, 4.0)])]);
    doc.paths = names.iter().map(|name| NamedPath { name: (*name).into(), path: path.clone(), ..Default::default() }).collect();
    doc
}

#[test]
fn plain_path_uses_the_same_descriptor_with_the_psd_and_psb_length_fields() {
    let doc = document(&["Plain"]);
    let psd = export(&doc, "path.psd", &ExportOptions::default()).unwrap().bytes;
    let file = PsdFile::from_bytes(&psd).unwrap();
    let data = &file.global_block(b"pths").expect("plain saved paths have a paths block").data;
    assert_eq!(data.len(), 122);
    let psb = export(&doc, "path.psb", &ExportOptions::default()).unwrap().bytes;
    let expected = [b"8B64pths".as_slice(), &122_u64.to_be_bytes(), data].concat();
    assert!(psb.windows(expected.len()).any(|w| w == expected), "PSB widens the length and keeps the PSD payload");
}

#[test]
fn only_saved_paths_get_name_entries_in_resource_order() {
    let names = ["Zigzag", "Črta"];
    let mut doc = document(&names);
    doc.work_path = Some(doc.paths[0].path.clone());
    doc.clipping_path = Some(ClippingPath { name: names[0].into(), flatness: 0.0 });
    let bytes = export(&doc, "paths.psd", &ExportOptions::default()).unwrap().bytes;
    let file = PsdFile::from_bytes(&bytes).unwrap();
    let block = VersionedDescriptor::from_bytes(&file.global_block(b"pths").unwrap().data).unwrap();
    assert_eq!(block.version, 16);
    assert!(block.descriptor.class_id.is("pathsDataClass"));
    assert_eq!(block.descriptor.items.len(), 1, "no selected symmetry path");
    let Some(Value::List(list)) = block.descriptor.get("pathList") else { panic!("no pathList") };
    assert_eq!(list.len(), names.len());
    for (entry, name) in list.iter().zip(names) {
        let Value::Descriptor(d) = entry else { panic!("expected a path descriptor") };
        assert!(d.class_id.is("pathInfoClass"));
        assert_eq!(d.items.len(), 1);
        assert_eq!(d.get("pathUnicodeName"), Some(&Value::Text(UnicodeString::new_nul(name))));
    }
    let opened = import("paths.psd", &bytes).unwrap().document;
    assert_eq!(opened.paths.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), names);
}

#[test]
fn only_a_layered_compatible_save_with_saved_paths_adds_the_block() {
    let mut doc = document(&["Plain"]);
    let opts = ExportOptions { psd_maximize_compatibility: false, ..Default::default() };
    let bytes = export(&doc, "paths.psd", &opts).unwrap().bytes;
    assert!(PsdFile::from_bytes(&bytes).unwrap().global_block(b"pths").is_none());
    let mut layerless = doc.clone();
    layerless.layers.clear();
    assert!(crate::document_to_psd(&layerless).unwrap().global_block(b"pths").is_none());
    doc.work_path = Some(doc.paths.pop().unwrap().path);
    let bytes = export(&doc, "paths.psd", &ExportOptions::default()).unwrap().bytes;
    assert!(PsdFile::from_bytes(&bytes).unwrap().global_block(b"pths").is_none());
}

#[test]
fn plain_paths_preserve_an_unreadable_paths_block() {
    let mut doc = document(&["Plain"]);
    let opaque = vec![0, 0, 0, 17];
    doc.metadata.psd_global_blocks.push((*b"8BIM", *b"pths", std::sync::Arc::new(opaque.clone())));
    let file = crate::document_to_psd(&doc).unwrap();
    assert_eq!(file.global_block(b"pths").unwrap().data, opaque);
}
