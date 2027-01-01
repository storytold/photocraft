//! #26913: Export Contents on a smart object made from layers suggests `<name>.psb` and writes a version 2 PSB, where
//! a placed `.pcraft` file is still suggested and written as that file.

use std::sync::Arc;

use photocraft_doc::{Document, LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;
use crate::smart_cmds::{ContentsExport, contents_for_export, contents_for_path, contents_of, decode_source, encode_source};

/// The signature and version of a PSB: `8BPS`, then 2.
const PSB_HEAD: &[u8] = b"8BPS\x00\x02";

/// A new layer `name` in the active document, with paint over `area`.
fn painted(s: &mut Session, name: &str, area: Rect) -> u64 {
    let id = s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap();
    s.edit("paint", |doc, _| {
        doc.layer_mut(LayerId(id)).unwrap().surface_mut().unwrap().fill_rect(area, &[0.0, 0.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    id
}

/// A 400 × 200 px document whose layers `layers` were converted to one smart object together.
fn converted(layers: &[(&str, Rect)]) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 200})).unwrap();
    // Selected once all exist: a new layer becomes the only selected one.
    let ids: Vec<u64> = layers.iter().map(|(name, area)| painted(&mut s, name, *area)).collect();
    for (i, id) in ids.into_iter().enumerate() {
        s.execute("layer.select", if i == 0 { json!({"layer": id}) } else { json!({"layer": id, "mode": "add"}) }).unwrap();
    }
    let id = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    (s, LayerId(id))
}

fn stored(s: &Session, id: LayerId) -> (String, Arc<Vec<u8>>) {
    contents_of(&s.active().unwrap().doc, id).unwrap()
}

/// What Export Contents suggests for `id` and writes under that name: the name, the bytes and the warnings.
fn exported(s: &Session, id: LayerId) -> (String, Arc<Vec<u8>>, Option<Vec<String>>) {
    let contents = contents_for_export(s, id).unwrap();
    let suggested = contents.suggested_name();
    let written = contents_for_path(s, &contents, &format!("/out/{suggested}")).unwrap();
    (suggested, written.bytes, written.warnings)
}

/// What a reader compares between the contents and the exported file.
fn shape(doc: &Document) -> (photocraft_geom::Size, photocraft_doc::ColorMode, photocraft_doc::SampleType, Vec<String>) {
    (doc.size, doc.mode, doc.depth, doc.layers.iter().map(|l| l.name.clone()).collect())
}

#[test]
fn a_converted_layer_is_suggested_and_written_as_a_version_2_psb() {
    let (s, id) = converted(&[("Conv", Rect::new(10, 20, 50, 60))]);
    let (name, bytes) = stored(&s, id);
    let (suggested, written, warnings) = exported(&s, id);
    assert_eq!(suggested, "Conv.psb");
    assert!(written.starts_with(PSB_HEAD), "{:?}", &written[..8.min(written.len())]);
    assert_eq!(warnings, Some(Vec::new()), "a plain pixel layer loses nothing in a PSB");
    let opened = photocraft_io::import("Conv.psb", &written).unwrap().document;
    assert_eq!(shape(&opened), shape(&decode_source(&name, &bytes).unwrap()));
    assert_eq!((opened.size.width, opened.size.height), (40, 40), "the painted 40 × 40 px");
}

#[test]
fn layers_converted_together_export_as_one_psb_that_holds_them_all() {
    let (s, id) = converted(&[("Lower", Rect::new(0, 0, 100, 60)), ("Upper", Rect::new(250, 10, 310, 40))]);
    let (name, bytes) = stored(&s, id);
    let (suggested, written, _) = exported(&s, id);
    assert_eq!(suggested, "Upper.psb", "named after the top layer, as the smart object is");
    assert!(written.starts_with(PSB_HEAD));
    let opened = photocraft_io::import(&suggested, &written).unwrap().document;
    assert_eq!(shape(&opened), shape(&decode_source(&name, &bytes).unwrap()));
    assert_eq!(opened.layers.len(), 2);
}

#[test]
fn converted_layers_saved_from_edit_contents_are_still_exported_as_a_psb() {
    let (mut s, id) = converted(&[("Conv", Rect::new(10, 20, 50, 60))]);
    let parent = s.active_index().unwrap();
    s.execute("layer.smartObjects.editContents", json!({"layer": id.0})).unwrap();
    painted(&mut s, "Added", Rect::new(0, 0, 5, 5));
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    s.set_active(parent);
    let (suggested, written, _) = exported(&s, id);
    assert_eq!(suggested, "Conv.psb");
    assert_eq!(photocraft_io::import(&suggested, &written).unwrap().document.layers.len(), 2);
}

#[test]
fn what_a_psb_cannot_keep_is_returned_as_warnings() {
    let s = crate::session();
    let mut contents = Document::new("Conv.pcraft", photocraft_geom::Size::new(8, 8), photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8);
    contents.metadata.text.push(("Comment".into(), "kept only by PhotoCraft's own format".into()));
    let bytes = Arc::new(encode_source(&contents).unwrap());
    let contents = ContentsExport { file_name: "Conv.pcraft".into(), bytes, from_layers: true, origin: None };
    let written = contents_for_path(&s, &contents, "/out/Conv.psb").unwrap();
    assert!(written.bytes.starts_with(PSB_HEAD));
    assert!(written.warnings.is_some_and(|w| !w.is_empty()));
}

/// Places `path` as a smart object in a new document.
fn placed(path: &str) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 200})).unwrap();
    let id = s.execute("file.placeEmbedded", json!({"path": path, "smartObject": true})).unwrap()["layer"].as_u64().unwrap();
    (s, LayerId(id))
}

#[test]
fn a_placed_pcraft_file_is_suggested_and_written_as_that_file() {
    let (mut source, id) = converted(&[("Conv", Rect::new(10, 20, 50, 60))]);
    let dir = tempfile::tempdir().unwrap();
    let path = |file: &str| dir.path().join(file).to_str().unwrap().to_string();
    // One file as File › Save writes it, with a preview, and the converted contents themselves, which have none.
    let saved = photocraft_io::export(&source.active().unwrap().doc, "saved.pcraft", &Default::default()).unwrap().bytes;
    std::fs::write(path("saved.pcraft"), saved).unwrap();
    source.execute("layer.smartObjects.exportContents", json!({"layer": id.0, "path": path("exported.pcraft")})).unwrap();
    for file in ["saved.pcraft", "exported.pcraft"] {
        let bytes = std::fs::read(path(file)).unwrap();
        let (s, id) = placed(&path(file));
        let (suggested, written, warnings) = exported(&s, id);
        assert_eq!(suggested, file);
        assert_eq!((written.as_slice(), warnings), (bytes.as_slice(), None), "{file}");
    }
}

#[test]
fn a_converted_layer_with_an_empty_name_is_exported_as_a_psb() {
    let (s, id) = converted(&[("", Rect::new(10, 20, 50, 60))]);
    assert_eq!(stored(&s, id).0, ".pcraft", "the premise: the stored name is all extension");
    let (suggested, written, _) = exported(&s, id);
    assert_eq!(suggested, "layer.psb");
    assert!(written.starts_with(PSB_HEAD));
}

/// A destination that is all extension (`.backup`) is a dotfile with none, as `Path::extension` reads it: the file is
/// written as it is, whichever contents are stored.
#[test]
fn a_destination_dotfile_has_no_extension_and_gets_the_file_as_it_is() {
    for name in ["Conv", ""] {
        let (s, id) = converted(&[(name, Rect::new(10, 20, 50, 60))]);
        let contents = contents_for_export(&s, id).unwrap();
        for path in ["/out/.backup", "/out/backup", "/out/.pcraft"] {
            let written = contents_for_path(&s, &contents, path).unwrap();
            assert_eq!((written.bytes.as_slice(), written.warnings), (contents.bytes.as_slice(), None), "{name:?} to {path}");
        }
        assert!(contents_for_path(&s, &contents, "/out/x.psb").unwrap().warnings.is_some(), "{name:?}: a path with an extension still converts");
    }
}

fn from_layers(doc: &Document, id: LayerId) -> bool {
    matches!(&doc.layer(id).unwrap().content, LayerContent::Smart(sm) if sm.from_layers)
}

/// The record that the contents were made from layers is what picks the PSB, so it must outlive a save in either
/// layered format and the contents edits after it, and end when a file takes the contents' place.
#[test]
fn the_record_outlives_saves_and_contents_edits_and_ends_with_a_replacing_file() {
    let (s, _) = converted(&[("Conv", Rect::new(10, 20, 50, 60))]);
    let dir = tempfile::tempdir().unwrap();
    for file in ["doc.pcraft", "doc.psd"] {
        let bytes = photocraft_io::export(&s.active().unwrap().doc, file, &Default::default()).unwrap().bytes;
        let mut reopened = crate::session();
        reopened.add_document(photocraft_io::import(file, &bytes).unwrap().document, None);
        let parent = reopened.active_index().unwrap();
        let doc = &reopened.active().unwrap().doc;
        let id = doc.walk().into_iter().find(|(_, _, l)| matches!(l.content, LayerContent::Smart(_))).map(|(_, _, l)| l.id).unwrap();
        assert!(from_layers(doc, id), "{file}");
        reopened.execute("layer.smartObjects.editContents", json!({"layer": id.0})).unwrap();
        painted(&mut reopened, "Added", Rect::new(0, 0, 5, 5));
        reopened.execute("layer.smartObjects.saveContents", json!({})).unwrap();
        reopened.set_active(parent);
        assert_eq!(exported(&reopened, id).0, "Conv.psb", "{file}");

        let replacement = dir.path().join("replacement.pcraft").to_str().unwrap().to_string();
        std::fs::write(&replacement, stored(&reopened, id).1.as_slice()).unwrap();
        reopened.execute("layer.smartObjects.replaceContents", json!({"layer": id.0, "path": replacement})).unwrap();
        assert!(!from_layers(&reopened.active().unwrap().doc, id), "{file}");
        assert_eq!(exported(&reopened, id).0, "replacement.pcraft", "{file}");
    }
}

/// A 32 × 32 px document saved (as far as its links know) in `folder`, with `red.png` there placed linked and its link
/// stored relative to the document.
fn linking_red(folder: &std::path::Path) -> (Session, LayerId) {
    let red = folder.join("red.png");
    let mut png = crate::session();
    png.execute("file.new", json!({"width": 32, "height": 32, "background": "#ff0000"})).unwrap();
    std::fs::write(&red, photocraft_io::export(&png.active().unwrap().doc, "red.png", &Default::default()).unwrap().bytes).unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.active_mut().unwrap().path = Some(folder.join("linking.pcraft").to_str().unwrap().to_string());
    s.execute("file.placeLinked", json!({"path": red.to_str().unwrap()})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("relative link", |doc, _| {
        if let Some(LayerContent::Smart(sm)) = doc.layer_mut(id).map(|l| &mut l.content) {
            sm.source = photocraft_doc::SmartSource::Linked { path: "red.png".into() };
        }
        Ok(())
    })
    .unwrap();
    (s, id)
}

/// Whether the PSB holds an editable smart object, not only its pixels.
fn keeps_a_smart_object(psb: &[u8]) -> bool {
    let doc = photocraft_io::import("out.psb", psb).unwrap().document;
    doc.walk().into_iter().any(|(_, _, l)| matches!(l.content, LayerContent::Smart(_)))
}

/// A relative link inside the contents is read from where the contents were embedded from, which is not the folder of
/// the document that holds them.
#[test]
fn a_relative_link_in_edited_embedded_contents_stays_a_smart_object_in_the_psb() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let (mut inner, _) = linking_red(dir.path());
    let inner_file = dir.path().join("inner.pcraft").to_str().unwrap().to_string();
    inner.execute("file.saveACopy", json!({"path": inner_file})).unwrap();

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.active_mut().unwrap().path = Some(other.path().join("outer.pcraft").to_str().unwrap().to_string());
    let id = LayerId(s.execute("file.placeEmbedded", json!({"path": inner_file, "smartObject": true})).unwrap()["layer"].as_u64().unwrap());
    let parent = s.active_index().unwrap();
    s.execute("layer.smartObjects.editContents", json!({"layer": id.0})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    s.set_active(parent);
    let contents = contents_for_export(&s, id).unwrap();
    assert!(keeps_a_smart_object(&contents_for_path(&s, &contents, "/out/inner.psb").unwrap().bytes));
}

/// Converted layers have no file they were embedded from: their relative links are still read from the document's
/// folder, as they were before the conversion.
#[test]
fn a_relative_link_in_converted_layers_stays_a_smart_object_in_the_psb() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, id) = linking_red(dir.path());
    let id = LayerId(s.execute("layer.smartObjects.convertToSmartObject", json!({"layer": id.0})).unwrap()["layer"].as_u64().unwrap());
    assert!(keeps_a_smart_object(&exported(&s, id).1));
}

#[test]
fn the_command_with_a_path_still_converts_by_its_extension() {
    let (mut s, id) = converted(&[("Conv", Rect::new(10, 20, 50, 60))]);
    let (_, bytes) = stored(&s, id);
    let dir = tempfile::tempdir().unwrap();
    let mut export = |file: &str| {
        let path = dir.path().join(file).to_str().unwrap().to_string();
        let r = s.execute("layer.smartObjects.exportContents", json!({"layer": id.0, "path": path})).unwrap();
        (std::fs::read(path).unwrap(), r["converted"].as_bool().unwrap())
    };
    let (native, converted) = export("out.pcraft");
    assert_eq!((native.as_slice(), converted), (bytes.as_slice(), false), "a .pcraft path gives the PhotoCraft file");
    let (psb, converted) = export("out.psb");
    assert!(psb.starts_with(PSB_HEAD) && converted);
    let (png, converted) = export("out.png");
    assert!(png.starts_with(b"\x89PNG") && converted);
}
