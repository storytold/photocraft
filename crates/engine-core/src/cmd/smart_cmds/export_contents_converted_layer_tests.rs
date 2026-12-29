//! #26913: Export Contents on a smart object made from layers suggests `<name>.psb` and writes a version 2 PSB, where
//! a placed `.pcraft` file is still suggested and written as that file.

use std::sync::Arc;

use photocraft_doc::{Document, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;
use crate::smart_cmds::{contents_for_path, contents_of, decode_source, encode_source, export_contents_name};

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
    let (name, bytes) = stored(s, id);
    let suggested = export_contents_name(&name, &bytes);
    let written = contents_for_path(s, &name, &bytes, &format!("/out/{suggested}")).unwrap();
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
    assert_eq!(export_contents_name("Conv.pcraft", &bytes), "Conv.psb");
    let written = contents_for_path(&s, "Conv.pcraft", &bytes, "/out/Conv.psb").unwrap();
    assert!(written.bytes.starts_with(PSB_HEAD));
    assert!(written.warnings.is_some_and(|w| !w.is_empty()));
}

#[test]
fn a_placed_pcraft_file_is_suggested_and_written_as_that_file() {
    let (source, _) = converted(&[("Conv", Rect::new(10, 20, 50, 60))]);
    let dir = tempfile::tempdir().unwrap();
    // A file as File › Save writes it.
    let file = photocraft_io::export(&source.active().unwrap().doc, "placed.pcraft", &Default::default()).unwrap().bytes;
    let path = dir.path().join("placed.pcraft").to_str().unwrap().to_string();
    std::fs::write(&path, &file).unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 200})).unwrap();
    let id = LayerId(s.execute("file.placeEmbedded", json!({"path": path, "smartObject": true})).unwrap()["layer"].as_u64().unwrap());
    let (suggested, written, warnings) = exported(&s, id);
    assert_eq!(suggested, "placed.pcraft");
    assert_eq!((written.as_slice(), warnings), (file.as_slice(), None));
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
