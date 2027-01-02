//! #13686: Contact Sheet II takes open documents as sources, saved or not, next to files:
//! `"useOpenDocuments": true` places every open document's current composite in tab order, and an
//! array `input` mixes file paths with `{"document": index}` and `{"documentId": id}`. A reference
//! to no open document is an error before any sheet is made.

use super::tests::{images, tmp};
use super::*;

const CMD: &str = "file.automate.contactSheetII";

/// A 40×40 document filled with `colour` (`#rrggbb`), never saved.
fn open(s: &mut Session, name: &str, colour: &str) {
    s.execute("file.new", json!({"width": 40, "height": 40, "background": colour, "name": name})).unwrap();
}

/// A 200×100 sheet of two cells side by side, no captions, with `extra` on top.
fn params(extra: Value) -> Value {
    let mut p = json!({"units": "pixels", "width": 200, "height": 100, "resolution": 72, "columns": 2, "rows": 1, "caption": false});
    if let (Some(p), Value::Object(extra)) = (p.as_object_mut(), extra) {
        p.extend(extra);
    }
    p
}

/// The flattened pixel at `(x, y)` of document `index`, as 8-bit RGB.
fn rgb(s: &Session, index: usize, x: usize, y: usize) -> [u8; 3] {
    let d = &s.documents()[index].doc;
    let px = photocraft_compose::flatten(d).px[y * d.size.width as usize + x];
    [px[0], px[1], px[2]].map(|v| (v * 255.0).round() as u8)
}

fn id_of(s: &Session, index: usize) -> String {
    s.documents()[index].doc.id.0.to_string()
}

#[test]
fn open_documents_place_each_documents_current_composite() {
    let mut s = crate::session();
    open(&mut s, "first", "#ffffff");
    // An edit that is neither flattened nor saved: a red layer over the white background.
    s.edit("Red Layer", |doc, active| {
        let mut surf = photocraft_doc::Surface::new(doc.pixel_format());
        surf.fill_rect(doc.bounds(), &[1.0, 0.0, 0.0, 1.0]);
        let layer = Layer::new("red", LayerContent::Raster(surf));
        *active = Some(layer.id);
        doc.layers.push(layer);
        Ok(())
    })
    .unwrap();
    open(&mut s, "second", "#0000ff");
    let before: Vec<_> = s.documents().iter().map(|d| (d.doc.layers.len(), d.is_dirty(), d.history.entries().len(), d.revision)).collect();
    assert_eq!(before[0].0, 2, "the first document keeps its two layers");

    let r = s.execute(CMD, params(json!({"useOpenDocuments": true}))).unwrap();
    assert_eq!((r["images"].as_u64(), r["pages"].as_u64()), (Some(2), Some(1)), "{r}");
    assert_eq!(r["documents"], json!([2]), "one sheet, after the two sources");
    assert_eq!(r["errors"], json!([]));
    assert_eq!(rgb(&s, 2, 50, 50), [255, 0, 0], "left cell: the first tab, with its unflattened layer");
    assert_eq!(rgb(&s, 2, 150, 50), [0, 0, 255], "right cell: the second tab");
    let after: Vec<_> = s.documents().iter().take(2).map(|d| (d.doc.layers.len(), d.is_dirty(), d.history.entries().len(), d.revision)).collect();
    assert_eq!(after, before, "the sources are untouched");

    // The sheet of the first run is an open document too, and a source of the next run; the sheet a run makes is not
    // a source of that run.
    let r = s.execute(CMD, params(json!({"useOpenDocuments": true, "columns": 3}))).unwrap();
    assert_eq!(r["images"].as_u64(), Some(3), "{r}");
    assert_eq!(s.documents().len(), 4);
}

#[test]
fn an_open_document_is_captioned_by_its_name() {
    let mut s = crate::session();
    open(&mut s, "Untitled-7", "#808080");
    let r = s.execute(CMD, params(json!({"useOpenDocuments": true, "caption": true, "flatten": false}))).unwrap();
    assert_eq!(r["images"].as_u64(), Some(1), "{r}");
    let sheet = &s.documents()[1].doc;
    let names: Vec<&str> = sheet.layers.iter().map(|l| l.name.as_str()).collect();
    assert!(names.contains(&"Untitled-7"), "a thumbnail and a caption named after the document: {names:?}");
    let captions: Vec<String> = sheet
        .layers
        .iter()
        .filter_map(|l| match &l.content {
            LayerContent::Text(t) => Some(t.text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(captions, ["Untitled-7"]);
}

/// The thumbnail layer of an open document is named as the document is, also when the name has a dot.
#[test]
fn an_open_documents_layer_keeps_its_whole_name() {
    let mut s = crate::session();
    open(&mut s, "photo v1.2", "#808080");
    let r = s.execute(CMD, params(json!({"useOpenDocuments": true, "caption": false, "flatten": false}))).unwrap();
    assert_eq!(r["images"].as_u64(), Some(1), "{r}");
    let names: Vec<&str> = s.documents()[1].doc.layers.iter().map(|l| l.name.as_str()).collect();
    assert!(names.contains(&"photo v1.2"), "{names:?}");
}

#[test]
fn files_and_document_references_mix_in_one_list() {
    let dir = tmp("sources-mix");
    let file = images(&dir, 1, 40, 40).remove(0);
    let mut s = crate::session();
    open(&mut s, "red", "#ff0000");
    open(&mut s, "blue", "#0000ff");
    let id = id_of(&s, 0);
    // By id as a string (what `inspect` reports), then the file, then by tab position.
    let r = s.execute(CMD, params(json!({"input": [{"documentId": id}, file, {"document": 1}], "columns": 3, "width": 300}))).unwrap();
    assert_eq!(r["images"].as_u64(), Some(3), "{r}");
    assert_eq!(r["errors"], json!([]));
    assert_eq!(rgb(&s, 2, 50, 50), [255, 0, 0], "first: the document by id");
    assert_eq!(rgb(&s, 2, 150, 50), [20, 20, 20], "second: the file");
    assert_eq!(rgb(&s, 2, 250, 50), [0, 0, 255], "third: the document by position");

    // The id as a number, and open documents before the entries of `input`.
    let id: u64 = id_of(&s, 1).parse().unwrap();
    let r = s.execute(CMD, params(json!({"input": [{"documentId": id}]}))).unwrap();
    assert_eq!(r["images"].as_u64(), Some(1), "{r}");
    let n = s.documents().len();
    let r = s.execute(CMD, params(json!({"useOpenDocuments": true, "input": [file], "columns": 10, "width": 1000}))).unwrap();
    assert_eq!(r["images"].as_u64(), Some(n as u64 + 1), "{r}");
    assert_eq!(rgb(&s, n, 50, 50), [255, 0, 0], "the open documents come first");
    assert_eq!(rgb(&s, n, n * 100 + 50, 50), [20, 20, 20], "then the file");
}

/// A reduced open document looks like its reduced composite: a white document under two black layers whose masks
/// cover complementary stripes is solid black, and stays so. Resampling the two masks apart would leave each
/// half covered and show the white through.
#[test]
fn an_open_document_is_reduced_as_its_composite() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 200, "background": "#ffffff", "name": "stripes"})).unwrap();
    for parity in [0, 1] {
        s.edit("Striped Layer", |doc, active| {
            let mut surf = photocraft_doc::Surface::new(doc.pixel_format());
            surf.fill_rect(doc.bounds(), &[0.0, 0.0, 0.0, 1.0]);
            let mut layer = Layer::new("black", LayerContent::Raster(surf));
            let mut mask = photocraft_doc::LayerMask::hide_all();
            mask.surface = photocraft_doc::Surface::new(photocraft_color::PixelFormat::GRAY8);
            for x in (parity..200).step_by(2) {
                mask.surface.fill_rect(photocraft_geom::Rect::new(x, 0, x + 1, 200), &[1.0]);
            }
            layer.mask = Some(mask);
            *active = Some(layer.id);
            doc.layers.push(layer);
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(rgb(&s, 0, 100, 100), [0, 0, 0], "the source's composite is black");
    let r = s.execute(CMD, params(json!({"useOpenDocuments": true}))).unwrap();
    assert_eq!(r["images"].as_u64(), Some(1), "{r}");
    let px = rgb(&s, 1, 50, 50);
    assert!(px.iter().all(|v| *v <= 2), "the thumbnail is black, not grey: {px:?}");
}

/// With Group Images by Folder each folder starts a sheet: the open documents are not mixed into the first folder's.
#[test]
fn with_group_by_folder_the_open_documents_start_their_own_sheet() {
    let dir = tmp("sources-group");
    images(&dir, 1, 40, 40);
    std::fs::create_dir_all(format!("{dir}/sub")).unwrap();
    images(&format!("{dir}/sub"), 1, 40, 40);
    let mut s = crate::session();
    open(&mut s, "red", "#ff0000");
    let r = s.execute(CMD, params(json!({"input": dir, "groupByFolder": true, "useOpenDocuments": true}))).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_eq!((r["pages"].as_u64(), r["images"].as_u64()), (Some(3), Some(3)), "the documents, the folder and its subfolder: {r}");
    assert_eq!(rgb(&s, 1, 50, 50), [255, 0, 0], "the first sheet holds the open document");
    assert_eq!(rgb(&s, 1, 150, 50), [255, 255, 255], "and none of the folder's images");
    assert_eq!(rgb(&s, 2, 50, 50), [20, 20, 20], "the next sheet is the top folder's image");
}

/// The same when only one folder has images: the documents are still a sheet of their own.
#[test]
fn with_group_by_folder_and_one_image_folder_the_open_documents_still_start_their_own_sheet() {
    let dir = tmp("sources-group-one");
    images(&dir, 1, 40, 40);
    let mut s = crate::session();
    open(&mut s, "red", "#ff0000");
    let r = s.execute(CMD, params(json!({"input": dir, "groupByFolder": true, "useOpenDocuments": true}))).unwrap();
    assert_eq!((r["pages"].as_u64(), r["images"].as_u64()), (Some(2), Some(2)), "{r}");
    assert_eq!(rgb(&s, 1, 50, 50), [255, 0, 0], "the first sheet holds the open document");
    assert_eq!(rgb(&s, 1, 150, 50), [255, 255, 255], "and not the folder's image");
    assert_eq!(rgb(&s, 2, 50, 50), [20, 20, 20], "the next sheet is the folder's image");
}

#[test]
fn an_unknown_document_reference_is_an_error() {
    let mut s = crate::session();
    open(&mut s, "only", "#ff0000");
    let id = id_of(&s, 0);
    let wrong_id = (id.parse::<u64>().unwrap() + 999_999).to_string();
    for entry in [
        json!({"document": 7}),
        json!({"document": -1}),
        json!({"document": 0.5}),
        json!({"document": "x"}),
        json!({"documentId": wrong_id}),
        json!({"documentId": true}),
        json!({"documentId": "not a number"}),
        json!({}),
        json!({"document": 0, "documentId": id}),
        json!({"name": "only"}),
    ] {
        let err = s.execute(CMD, params(json!({"input": [{"document": 0}, entry.clone()]}))).expect_err(&entry.to_string()).to_string();
        assert!(err.contains("\"input\"[1]"), "{entry}: the error names the entry: {err}");
        assert_eq!(s.documents().len(), 1, "{entry}: no sheet was made");
    }
}

#[test]
fn use_open_documents_without_documents_is_an_error() {
    let mut s = crate::session();
    let err = s.execute(CMD, params(json!({"useOpenDocuments": true}))).unwrap_err().to_string();
    assert!(err.contains("no images to place"), "{err}");
    assert!(s.documents().is_empty());
    // Off, the command still asks for its input.
    let err = s.execute(CMD, params(json!({"useOpenDocuments": false}))).unwrap_err().to_string();
    assert!(err.contains("missing \"input\""), "{err}");
}

#[test]
fn odd_inputs_do_not_panic() {
    let mut s = crate::session();
    open(&mut s, "only", "#ff0000");
    for p in [
        json!({"input": [null]}),
        json!({"input": [3]}),
        json!({"input": [[]]}),
        json!({"input": [{"document": 1e30}]}),
        json!({"input": [{"documentId": -3}]}),
        json!({"input": [{"documentId": 1.5}]}),
        json!({"input": 5}),
        json!({"useOpenDocuments": "yes"}),
        json!({"useOpenDocuments": 1, "input": []}),
    ] {
        assert!(s.execute(CMD, params(p.clone())).is_err(), "{p}");
        assert_eq!(s.documents().len(), 1, "{p}: no sheet was made");
    }
}

/// Not measured in the reference: an open document of another mode and depth goes through the same conversion as a
/// file of that mode.
#[test]
fn a_16_bit_grayscale_open_document_is_placed() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40, "mode": "gray", "depth": 16, "background": "white", "name": "grey"})).unwrap();
    let r = s.execute(CMD, params(json!({"useOpenDocuments": true, "columns": 1, "width": 100, "flatten": false}))).unwrap();
    assert_eq!((r["images"].as_u64(), r["errors"].clone()), (Some(1), json!([])), "{r}");
    let [red, green, blue] = rgb(&s, 1, 50, 50);
    assert!(red >= 254 && green >= 254 && blue >= 254, "white stays white: {red} {green} {blue}");
    let thumbnail = s.documents()[1].doc.layers.iter().find(|l| l.name == "grey").expect("a thumbnail layer named after the document");
    assert!(thumbnail.surface().is_some_and(|surf| !surf.content_bounds().is_empty()));
}

#[test]
fn the_params_doc_names_the_new_sources_and_unknown_keys_are_still_refused() {
    let spec = specs().into_iter().find(|c| c.id == CMD).unwrap();
    for part in ["\"useOpenDocuments\":bool=false", "{\"document\":index}", "{\"documentId\":id}"] {
        assert!(spec.params.contains(part), "{part} in {}", spec.params);
    }
    let schema = crate::param_schema::Params::parse(spec.params).expect("the doc still follows the grammar");
    assert_eq!(schema.render(), spec.params, "and reads back as written");
    assert!(schema.has_key("useOpenDocuments") && schema.has_key("input"));
    let mut s = crate::session();
    let err = s.execute(CMD, params(json!({"useOpenDocuments": true, "useOpenDocument": true}))).unwrap_err().to_string();
    assert!(err.contains("unknown parameter `useOpenDocument`"), "{err}");
}
