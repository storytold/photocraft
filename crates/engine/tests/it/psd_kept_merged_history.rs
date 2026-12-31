//! #4089 through the session: a PSD opened and saved without an edit keeps the merged image the
//! file was saved with; an edit renders it from the layers again, and undoing the edit brings the
//! file's own image back. The file stores a merged image that differs from its layers (blue over a
//! red layer), as one does whose adjustment layers we composite differently.

use craft_psd::{Compression, PsdFile};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_engine::Session;
use photocraft_engine::actions_cmds::{Action, ActionList, ActionStep, ActionsExt, ActionsFile};
use photocraft_engine::file_cmds::open_bytes_as;
use photocraft_geom::Size;
use serde_json::json;

fn file_with_foreign_merged() -> (Vec<u8>, Vec<u8>) {
    let mut doc = Document::new("kept", Size::new(5, 3), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("red", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(doc.bounds(), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(layer);
    let mut file = PsdFile::from_bytes(&photocraft_io::export(&doc, "x.psd", &Default::default()).unwrap().bytes).unwrap();
    let mut planes = file.decode_merged().unwrap();
    let plane = 5 * 3;
    planes[..plane].fill(0);
    planes[2 * plane..3 * plane].fill(255);
    file.image_data = craft_psd::ImageData::encode(Compression::Rle, &planes, &file.header).unwrap();
    (file.to_bytes().unwrap(), planes)
}

#[test]
fn saving_keeps_the_files_merged_image_until_an_edit_and_again_after_undo() {
    let (bytes, stored) = file_with_foreign_merged();
    let mut s = Session::new();
    open_bytes_as(&mut s, "kept.psd", &bytes, None, None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let saved = |s: &mut Session, name: &str| {
        let path = dir.path().join(name);
        s.execute("file.saveACopy", json!({"path": path.to_string_lossy()})).unwrap();
        PsdFile::from_bytes(&std::fs::read(&path).unwrap()).unwrap().decode_merged().unwrap()
    };
    assert_eq!(saved(&mut s, "unchanged.psd"), stored, "opened and saved: the file's own merged image");

    let id = s.active().unwrap().doc.layers[0].id;
    s.execute("layer.setProps", json!({"layer": id.0, "opacity": 0.25})).unwrap();
    assert_ne!(saved(&mut s, "edited.psd"), stored, "after an edit the merged image shows the layers");

    assert!(s.undo());
    assert_eq!(saved(&mut s, "undone.psd"), stored, "undo restores the state the file's image shows");
}

/// The opened layer's first tile, held weakly: it upgrades while anything keeps it in memory.
fn opened_tile(s: &Session) -> std::sync::Weak<photocraft_raster::Tile> {
    let doc = &s.active().unwrap().doc;
    let (_, tile) = doc.layers[0].surface().unwrap().tiles().next().unwrap();
    std::sync::Arc::downgrade(tile)
}

/// #34365: once the opened state is gone from the history, the state kept for the merged image does not hold the opened
/// pixels of a layer painted over since.
#[test]
fn an_edited_document_lets_go_of_the_opened_pixels_with_its_history() {
    let (bytes, _) = file_with_foreign_merged();
    let mut s = Session::new();
    open_bytes_as(&mut s, "kept.psd", &bytes, None, None).unwrap();
    s.execute("history.deleteSnapshot", json!({"snapshot": 0})).unwrap();
    let tile = opened_tile(&s);
    s.execute("image.adjustments.invert", json!({})).unwrap();
    assert!(tile.upgrade().is_some(), "Undo still needs them");

    s.execute("edit.purge.histories", json!({})).unwrap();
    // Any limit the current picture alone is over makes the engine give up the opened document.
    let st = s.active_mut().unwrap();
    st.history.max_bytes = 1;
    st.trim_history();
    assert!(st.opened_document().is_none(), "the engine gave the opened document up");
    assert!(tile.upgrade().is_none(), "nothing else keeps its pixels");
}

/// An edit of pixels drops the kept image from the new state only: Undo brings the opened state back with its own.
#[test]
fn undoing_an_edit_of_pixels_brings_the_files_merged_image_back() {
    let (bytes, stored) = file_with_foreign_merged();
    let mut s = Session::new();
    open_bytes_as(&mut s, "kept.psd", &bytes, None, None).unwrap();
    s.execute("image.adjustments.invert", json!({})).unwrap();
    assert!(s.active().unwrap().doc.metadata.psd_merged.is_none(), "the edited state can't write it");
    assert!(s.undo());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("undone.psd");
    s.execute("file.saveACopy", json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(PsdFile::from_bytes(&std::fs::read(&path).unwrap()).unwrap().decode_merged().unwrap(), stored);
}

/// Hiding a layer and showing it again leaves the document as it was opened, so its save still writes the file's image.
#[test]
fn a_layer_hidden_and_shown_again_keeps_the_files_merged_image() {
    let (bytes, stored) = file_with_foreign_merged();
    let mut s = Session::new();
    open_bytes_as(&mut s, "kept.psd", &bytes, None, None).unwrap();
    let id = s.active().unwrap().doc.layers[0].id;
    for visible in [false, true] {
        s.execute("layer.setProps", json!({"layer": id.0, "visible": visible})).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shown.psd");
    s.execute("file.saveACopy", json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(PsdFile::from_bytes(&std::fs::read(&path).unwrap()).unwrap().decode_merged().unwrap(), stored);
}

/// The kept image is no content of the document: an action whose steps cancel out made no change, though its edits of
/// pixels let the image go. No history state is made and the opened state stays, with the file's image.
#[test]
fn an_action_that_changes_nothing_makes_no_state_and_keeps_the_files_merged_image() {
    let (bytes, _) = file_with_foreign_merged();
    let mut s = Session::new();
    open_bytes_as(&mut s, "kept.psd", &bytes, None, None).unwrap();
    s.execute("actions.setHistory", json!({"singleState": true})).unwrap();
    let invert = || ActionStep::new("image.adjustments.invert", json!({}));
    s.actions_mut().list = ActionList::from_file(ActionsFile::new(vec![Action::new("Twice", vec![invert(), invert()])], Vec::new()));
    let result = s.execute("actions.play", json!({"action": 0})).unwrap();
    assert!(result.get("failed").is_none(), "{result}");
    let st = s.active().unwrap();
    assert_eq!(st.history.undo_label(), None);
    assert!(photocraft_doc::PsdMergedImage::for_unchanged(&st.doc).is_some());
}
