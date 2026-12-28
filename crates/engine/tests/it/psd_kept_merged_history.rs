//! #4089 through the session: a PSD opened and saved without an edit keeps the merged image the
//! file was saved with; an edit renders it from the layers again, and undoing the edit brings the
//! file's own image back. The file stores a merged image that differs from its layers (blue over a
//! red layer), as one does whose adjustment layers we composite differently.

use craft_psd::{Compression, PsdFile};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_engine::Session;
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
